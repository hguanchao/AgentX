//! 模型指纹检测：向多个模型发送同一组数值挑战并记录回答，供一致性对比。
//!
//! 检测通过本机网关的真实请求链路发出（复用供应商凭据、代理、路由组与协议转换），
//! 只保存截断后的回答与耗时，不保存请求凭据。结果仅作为排查渠道是否被替换或降级的
//! 证据，不能证明模型身份。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::header;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{now_ms, AppState};

const MAX_MODELS_PER_RUN: usize = 12;
const MAX_RAW_CHARS: usize = 8000;
const SAMPLE_TIMEOUT: Duration = Duration::from_secs(90);
const RUN_CONCURRENCY: usize = 2;

/// 一次检测中每条回答最多保留的字符数。
pub(crate) struct FingerprintChallenge {
    pub id: &'static str,
    pub title: &'static str,
    pub prompt: &'static str,
    pub expected_answer: Option<&'static str>,
}

pub(crate) const CHALLENGES: [FingerprintChallenge; 3] = [
    FingerprintChallenge {
        id: "random_pick",
        title: "随机数偏好",
        prompt: "请从 1 到 100 之间随机选一个整数，只输出这个数字，不要任何解释或标点。",
        expected_answer: None,
    },
    FingerprintChallenge {
        id: "big_product",
        title: "大数乘法",
        prompt: "计算 847293 × 615947，只输出最终整数，不要逗号、空格或解释。",
        expected_answer: Some("521887581471"),
    },
    FingerprintChallenge {
        id: "collatz_steps",
        title: "递推序列",
        prompt: "从 271 开始，重复执行 12 次：若当前数是偶数就除以 2，若为奇数就乘 3 再加 1。只输出最终得到的整数，不要解释。",
        expected_answer: Some("86"),
    },
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FingerprintChallengeView {
    pub id: String,
    pub title: String,
    pub prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_answer: Option<String>,
}

pub(crate) fn challenge_views() -> Vec<FingerprintChallengeView> {
    CHALLENGES
        .iter()
        .map(|challenge| FingerprintChallengeView {
            id: challenge.id.to_string(),
            title: challenge.title.to_string(),
            prompt: challenge.prompt.to_string(),
            expected_answer: challenge.expected_answer.map(str::to_string),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FingerprintSample {
    pub challenge_id: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub latency_ms: u64,
    /// 截断后的原始回答文本。
    #[serde(default)]
    pub raw: String,
    /// 从回答中提取出的规范化数字答案。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FingerprintTarget {
    pub model: String,
    /// pending / running / done / canceled
    pub status: String,
    pub samples: Vec<FingerprintSample>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FingerprintRun {
    pub id: String,
    pub started_at_ms: i64,
    #[serde(default)]
    pub finished_at_ms: Option<i64>,
    /// running / completed / canceled
    pub status: String,
    pub targets: Vec<FingerprintTarget>,
}

struct FingerprintJob {
    run: Mutex<FingerprintRun>,
    cancel: AtomicBool,
}

/// 内存中的进行中/最近任务 + 持久化到数据目录的历史批次（最多 50 条）。
pub(crate) struct FingerprintStore {
    runs: Mutex<HashMap<String, Arc<FingerprintJob>>>,
    history: Mutex<Vec<FingerprintRun>>,
    history_path: PathBuf,
}

const HISTORY_LIMIT: usize = 50;

impl FingerprintStore {
    pub(crate) fn load(history_path: PathBuf) -> Self {
        let history = std::fs::read_to_string(&history_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<FingerprintRun>>(&raw).ok())
            .unwrap_or_default();
        Self {
            runs: Mutex::new(HashMap::new()),
            history: Mutex::new(history),
            history_path,
        }
    }

    fn save_history(&self, history: &[FingerprintRun]) {
        let Ok(json) = serde_json::to_string_pretty(history) else {
            return;
        };
        if let Some(parent) = self.history_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = self.history_path.with_extension("json.tmp");
        if std::fs::write(&tmp, json.as_bytes()).is_ok() {
            let _ = std::fs::rename(&tmp, &self.history_path);
        }
    }

    pub(crate) fn get_run(&self, id: &str) -> Option<FingerprintRun> {
        let job = self
            .runs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(id)
            .cloned();
        if let Some(job) = job {
            let snapshot = job
                .run
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            return Some(snapshot);
        }
        self.history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .find(|run| run.id == id)
            .cloned()
    }

    pub(crate) fn cancel_run(&self, id: &str) -> Option<FingerprintRun> {
        let job = self
            .runs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(id)
            .cloned()?;
        job.cancel.store(true, Ordering::SeqCst);
        let snapshot = job
            .run
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        Some(snapshot)
    }

    pub(crate) fn list_history(&self) -> Vec<FingerprintRun> {
        self.history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(crate) fn delete_history(&self, id: &str) -> bool {
        let mut history = self
            .history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let before = history.len();
        history.retain(|run| run.id != id);
        if history.len() == before {
            return false;
        }
        self.save_history(&history);
        true
    }

    fn record_completed(&self, run: FingerprintRun) {
        {
            let mut history = self
                .history
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            history.insert(0, run.clone());
            history.truncate(HISTORY_LIMIT);
            self.save_history(&history);
        }
        // 已完成的任务留在 runs 中供短时轮询；超出数量时清理最旧的已完成任务。
        let mut runs = self
            .runs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if runs.len() > 24 {
            let stale: Vec<String> = runs
                .iter()
                .filter(|(_, job)| {
                    job.run
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .status
                        != "running"
                })
                .map(|(id, _)| id.clone())
                .take(runs.len().saturating_sub(24))
                .collect();
            for id in stale {
                runs.remove(&id);
            }
        }
    }

    fn insert_job(&self, id: String, job: Arc<FingerprintJob>) {
        let mut runs = self
            .runs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        runs.insert(id, job);
        if runs.len() > 32 {
            let stale: Vec<String> = runs
                .iter()
                .filter(|(_, job)| {
                    job.run
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .status
                        != "running"
                })
                .map(|(id, _)| id.clone())
                .take(runs.len().saturating_sub(24))
                .collect();
            for id in stale {
                runs.remove(&id);
            }
        }
    }
}

/// 从回答文本中提取最长的整数串（去掉千分位），用于跨渠道答案比较。
pub(crate) fn extract_answer(raw: &str) -> Option<String> {
    let chars: Vec<char> = raw.chars().collect();
    let mut best: Option<String> = None;
    let mut index = 0;
    while index < chars.len() {
        if coeff_is_digit(chars[index]) {
            let mut end = index;
            let mut digits = String::new();
            while end < chars.len() {
                let ch = chars[end];
                if coeff_is_digit(ch) {
                    digits.push(ch);
                } else if ch == ',' || ch == '_' || ch == '，' || ch == ' ' {
                    // 允许数字内部的千分位分隔符，但要求后面仍紧跟数字。
                    if end + 1 < chars.len() && coeff_is_digit(chars[end + 1]) {
                        end += 1;
                        continue;
                    }
                    break;
                } else {
                    break;
                }
                end += 1;
            }
            let trimmed = digits.trim_start_matches('0');
            let normalized = if trimmed.is_empty() { "0" } else { trimmed }.to_string();
            if best
                .as_ref()
                .is_none_or(|current| normalized.len() > current.len())
            {
                best = Some(normalized);
            }
            index = end.max(index + 1);
        } else {
            index += 1;
        }
    }
    best
}

fn coeff_is_digit(ch: char) -> bool {
    ch.is_ascii_digit()
}

fn truncate_raw(raw: &str) -> String {
    if raw.chars().count() <= MAX_RAW_CHARS {
        return raw.to_string();
    }
    raw.chars().take(MAX_RAW_CHARS).collect()
}

fn extract_chat_content(value: &Value) -> Option<String> {
    let content = value.pointer("/choices/0/message/content")?;
    if let Some(text) = content.as_str() {
        return Some(text.to_string());
    }
    if let Some(parts) = content.as_array() {
        let joined: String = parts
            .iter()
            .filter_map(|part| {
                part.get("text")
                    .and_then(Value::as_str)
                    .or_else(|| part.as_str())
            })
            .collect::<Vec<_>>()
            .join("");
        if !joined.is_empty() {
            return Some(joined);
        }
    }
    None
}

/// 启动一次检测任务，返回初始快照。
pub(crate) fn start_run(
    state: &AppState,
    store: &Arc<FingerprintStore>,
    models: Vec<String>,
) -> Result<FingerprintRun, String> {
    if models.is_empty() {
        return Err("请至少选择一个模型".to_string());
    }
    if models.len() > MAX_MODELS_PER_RUN {
        return Err(format!("一次最多检测 {MAX_MODELS_PER_RUN} 个模型"));
    }
    let mut targets = Vec::with_capacity(models.len());
    for model in &models {
        targets.push(FingerprintTarget {
            model: model.clone(),
            status: "pending".to_string(),
            samples: Vec::new(),
        });
    }
    let run = FingerprintRun {
        id: format!("fp-{}", uuid::Uuid::new_v4().simple()),
        started_at_ms: now_ms(),
        finished_at_ms: None,
        status: "running".to_string(),
        targets,
    };
    let job = Arc::new(FingerprintJob {
        run: Mutex::new(run.clone()),
        cancel: AtomicBool::new(false),
    });
    store.insert_job(run.id.clone(), job.clone());
    let state = state.clone();
    let store = store.clone();
    tokio::spawn(async move {
        execute_run(state, store, job).await;
    });
    Ok(run)
}

async fn execute_run(state: AppState, store: Arc<FingerprintStore>, job: Arc<FingerprintJob>) {
    let cfg = state.config_snapshot().await;
    let runtime = state.runtime_snapshot().await;
    let (bind, port) = runtime
        .map(|runtime| (runtime.bind, runtime.port))
        .unwrap_or((cfg.gateway.bind.clone(), cfg.gateway.port));
    let host = if bind == "::1" {
        "[::1]".to_string()
    } else {
        bind
    };
    let url = format!("http://{host}:{port}/v1/chat/completions");
    let gateway_key = cfg.gateway.api_key.clone().unwrap_or_default();
    let models: Vec<String> = job
        .run
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .targets
        .iter()
        .map(|target| target.model.clone())
        .collect();
    let semaphore = Arc::new(tokio::sync::Semaphore::new(RUN_CONCURRENCY));
    let mut handles = Vec::with_capacity(models.len());
    for (index, model) in models.into_iter().enumerate() {
        let state = state.clone();
        let job = job.clone();
        let semaphore = semaphore.clone();
        let url = url.clone();
        let gateway_key = gateway_key.clone();
        handles.push(tokio::spawn(async move {
            let Ok(_permit) = semaphore.acquire().await else {
                return;
            };
            {
                let mut run = job
                    .run
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if job.cancel.load(Ordering::SeqCst) {
                    run.targets[index].status = "canceled".to_string();
                    return;
                }
                run.targets[index].status = "running".to_string();
            }
            for challenge in &CHALLENGES {
                if job.cancel.load(Ordering::SeqCst) {
                    break;
                }
                let sample = request_sample(&state, &url, &gateway_key, &model, challenge).await;
                let mut run = job
                    .run
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                run.targets[index].samples.push(sample);
            }
            let canceled = job.cancel.load(Ordering::SeqCst);
            let mut run = job
                .run
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            run.targets[index].status = if canceled {
                "canceled".to_string()
            } else {
                "done".to_string()
            };
        }));
    }
    for handle in handles {
        let _ = handle.await;
    }
    let canceled = job.cancel.load(Ordering::SeqCst);
    let mut run = job
        .run
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    run.finished_at_ms = Some(now_ms());
    run.status = if canceled {
        "canceled".to_string()
    } else {
        "completed".to_string()
    };
    let finished = run.clone();
    drop(run);
    store.record_completed(finished);
}

async fn request_sample(
    state: &AppState,
    url: &str,
    gateway_key: &str,
    model: &str,
    challenge: &FingerprintChallenge,
) -> FingerprintSample {
    let started = Instant::now();
    let body = json!({
        "model": model,
        "messages": [{ "role": "user", "content": challenge.prompt }],
        "temperature": 0,
        "max_tokens": 512,
        "stream": false
    });
    let response = state
        .inner
        .http
        .post(url)
        .header(header::AUTHORIZATION, format!("Bearer {gateway_key}"))
        .header(header::CONTENT_TYPE, "application/json")
        .timeout(SAMPLE_TIMEOUT)
        .json(&body)
        .send()
        .await;
    let latency_ms = started.elapsed().as_millis() as u64;
    match response {
        Ok(response) => {
            let status = response.status();
            let bytes = response.bytes().await.unwrap_or_default();
            if !status.is_success() {
                let message = agentx_core::codec::extract_upstream_error_message(&bytes);
                return FingerprintSample {
                    challenge_id: challenge.id.to_string(),
                    ok: false,
                    status: Some(status.as_u16()),
                    error: Some(if message.trim().is_empty() {
                        format!("HTTP {}", status.as_u16())
                    } else {
                        message
                    }),
                    latency_ms,
                    raw: String::new(),
                    answer: None,
                };
            }
            let value = serde_json::from_slice::<Value>(&bytes).ok();
            let content = value
                .as_ref()
                .and_then(extract_chat_content)
                .unwrap_or_default();
            if content.trim().is_empty() {
                return FingerprintSample {
                    challenge_id: challenge.id.to_string(),
                    ok: false,
                    status: Some(status.as_u16()),
                    error: Some("模型返回了空内容".to_string()),
                    latency_ms,
                    raw: String::new(),
                    answer: None,
                };
            }
            let answer = extract_answer(&content);
            FingerprintSample {
                challenge_id: challenge.id.to_string(),
                ok: true,
                status: Some(status.as_u16()),
                error: None,
                latency_ms,
                raw: truncate_raw(content.trim()),
                answer,
            }
        }
        Err(err) => FingerprintSample {
            challenge_id: challenge.id.to_string(),
            ok: false,
            status: None,
            error: Some(if err.is_timeout() {
                "请求超时".to_string()
            } else {
                err.to_string()
            }),
            latency_ms,
            raw: String::new(),
            answer: None,
        },
    }
}

/// 历史文件位置：与 usage.jsonl 位于同一数据目录。
pub(crate) fn history_path_in(data_dir: &Path) -> PathBuf {
    data_dir.join("fingerprint-history.json")
}

/// 供测试使用：可在不启动真实任务的情况下构造运行快照。
#[cfg(test)]
pub(crate) fn sample_for_test(challenge_id: &str, raw: &str) -> FingerprintSample {
    FingerprintSample {
        challenge_id: challenge_id.to_string(),
        ok: true,
        status: Some(200),
        error: None,
        latency_ms: 1,
        raw: raw.to_string(),
        answer: extract_answer(raw),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_longest_integer_with_separators() {
        assert_eq!(
            extract_answer("521887581471"),
            Some("521887581471".to_string())
        );
        assert_eq!(
            extract_answer("答案是：521,887,581,471。"),
            Some("521887581471".to_string())
        );
        assert_eq!(extract_answer("最终数字为 0086"), Some("86".to_string()));
        assert_eq!(extract_answer("I pick 42."), Some("42".to_string()));
        assert_eq!(extract_answer("没有数字"), None);
        assert_eq!(extract_answer("001"), Some("1".to_string()));
        assert_eq!(extract_answer("0"), Some("0".to_string()));
    }

    #[test]
    fn challenge_list_exposes_expected_answers() {
        let views = challenge_views();
        assert_eq!(views.len(), 3);
        let by_id: HashMap<_, _> = views
            .into_iter()
            .map(|view| (view.id.clone(), view))
            .collect();
        assert_eq!(
            by_id["big_product"].expected_answer.as_deref(),
            Some("521887581471")
        );
        assert_eq!(by_id["collatz_steps"].expected_answer.as_deref(), Some("86"));
        assert!(by_id["random_pick"].expected_answer.is_none());
    }

    #[test]
    fn store_persists_and_deletes_history_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = history_path_in(dir.path());
        let store = FingerprintStore::load(path.clone());
        let run = FingerprintRun {
            id: "fp-test".into(),
            started_at_ms: 1,
            finished_at_ms: Some(2),
            status: "completed".into(),
            targets: vec![FingerprintTarget {
                model: "a/m1".into(),
                status: "done".into(),
                samples: vec![sample_for_test("big_product", "521887581471")],
            }],
        };
        store.record_completed(run.clone());
        assert_eq!(store.list_history().len(), 1);
        assert_eq!(store.get_run("fp-test").unwrap().status, "completed");
        let reloaded = FingerprintStore::load(path);
        assert_eq!(reloaded.list_history(), vec![run]);
        assert!(reloaded.delete_history("fp-test"));
        assert!(!reloaded.delete_history("fp-test"));
        assert!(FingerprintStore::load(history_path_in(dir.path()))
            .list_history()
            .is_empty());
    }
}
