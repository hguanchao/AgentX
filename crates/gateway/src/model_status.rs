//! 模型临时下架：上游明确提示模型不存在或已废弃时，把该供应商的上游模型
//! 从选路与模型目录中临时移除，过期后自动恢复，也支持手动恢复。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::upstream::UpstreamFailure;

/// 临时下架时长：24 小时后自动恢复，避免模型重新可用后一直不可见。
pub(crate) const DELIST_TTL_MS: i64 = 24 * 60 * 60 * 1000;
const MAX_DELISTED: usize = 200;
const MAX_REASON_CHARS: usize = 240;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DelistedModel {
    pub provider_id: String,
    #[serde(default)]
    pub provider_name: String,
    /// 上游实际模型名（model_map 解析后的名称）。
    pub upstream_model: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    pub detected_at_ms: i64,
    pub expires_at_ms: i64,
}

pub(crate) struct DelistedModelStore {
    entries: Mutex<Vec<DelistedModel>>,
    path: PathBuf,
}

impl DelistedModelStore {
    pub(crate) fn load(path: PathBuf) -> Self {
        let entries = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<DelistedModel>>(&raw).ok())
            .unwrap_or_default();
        Self {
            entries: Mutex::new(entries),
            path,
        }
    }

    fn save(path: &Path, entries: &[DelistedModel]) {
        let Ok(json) = serde_json::to_string_pretty(entries) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json.as_bytes()).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }

    fn prune(entries: &mut Vec<DelistedModel>, now: i64) -> bool {
        let before = entries.len();
        entries.retain(|entry| entry.expires_at_ms > now);
        entries.len() != before
    }

    /// 当前生效的临时下架记录，按发现时间从新到旧。
    pub(crate) fn active(&self, now: i64) -> Vec<DelistedModel> {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if Self::prune(&mut entries, now) {
            Self::save(&self.path, &entries);
        }
        let mut out = entries.clone();
        out.sort_by(|a, b| b.detected_at_ms.cmp(&a.detected_at_ms));
        out
    }

    pub(crate) fn is_active(&self, provider_id: &str, upstream_model: &str, now: i64) -> bool {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if Self::prune(&mut entries, now) {
            Self::save(&self.path, &entries);
        }
        entries
            .iter()
            .any(|entry| entry.provider_id == provider_id && entry.upstream_model == upstream_model)
    }

    /// 记录（或刷新）一次临时下架；返回是否为新增条目。
    pub(crate) fn mark(
        &self,
        provider_id: &str,
        provider_name: &str,
        upstream_model: &str,
        reason: &str,
        status: Option<u16>,
        now: i64,
    ) -> bool {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune(&mut entries, now);
        let reason: String = reason.chars().take(MAX_REASON_CHARS).collect();
        let expires_at_ms = now.saturating_add(DELIST_TTL_MS);
        if let Some(existing) = entries.iter_mut().find(|entry| {
            entry.provider_id == provider_id && entry.upstream_model == upstream_model
        }) {
            existing.provider_name = provider_name.to_string();
            existing.reason = reason;
            existing.status = status;
            existing.detected_at_ms = now;
            existing.expires_at_ms = expires_at_ms;
            Self::save(&self.path, &entries);
            return false;
        }
        entries.push(DelistedModel {
            provider_id: provider_id.to_string(),
            provider_name: provider_name.to_string(),
            upstream_model: upstream_model.to_string(),
            reason,
            status,
            detected_at_ms: now,
            expires_at_ms,
        });
        entries.sort_by(|a, b| b.detected_at_ms.cmp(&a.detected_at_ms));
        entries.truncate(MAX_DELISTED);
        Self::save(&self.path, &entries);
        true
    }

    pub(crate) fn clear(&self, provider_id: &str, upstream_model: &str) -> bool {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let before = entries.len();
        entries.retain(|entry| {
            !(entry.provider_id == provider_id && entry.upstream_model == upstream_model)
        });
        if entries.len() != before {
            Self::save(&self.path, &entries);
            true
        } else {
            false
        }
    }
}

/// 与 usage.jsonl 位于同一数据目录。
pub(crate) fn store_path_in(data_dir: &Path) -> PathBuf {
    data_dir.join("delisted-models.json")
}

/// 判断一次上游失败是否明确指向「模型不存在 / 已废弃 / 不支持」。
/// 返回用于展示给用户的原因文本。
pub(crate) fn detect_model_deprecation(failure: &UpstreamFailure) -> Option<String> {
    let UpstreamFailure::Http { status, body, .. } = failure else {
        return None;
    };
    let code = status.as_u16();
    if matches!(code, 401 | 403 | 408 | 409 | 425 | 429) || status.is_server_error() {
        return None;
    }
    let message = agentx_core::codec::extract_upstream_error_message(body);
    let raw = String::from_utf8_lossy(body);
    let text = format!("{message}\n{raw}").to_lowercase();
    let mentions_model = text.contains("model")
        || text.contains("模型")
        || text.contains("deployment")
        || text.contains("部署");
    let strong_markers = [
        "model_not_found",
        "model not found",
        "model_not_exist",
        "no such model",
        "unknown model",
        "invalid model",
        "unsupported model",
        "model is not supported",
        "deprecated",
        "decommissioned",
        "retired",
        "sunset",
        "end of life",
        "模型不存在",
        "模型未找到",
        "模型已下线",
        "模型已废弃",
        "模型已弃用",
        "不支持该模型",
        "模型不可用",
        "模型已停用",
    ];
    if strong_markers.iter().any(|needle| text.contains(needle)) {
        return Some(message);
    }
    if mentions_model
        && (text.contains("does not exist")
            || text.contains("not supported")
            || text.contains("not found")
            || text.contains("不存在")
            || text.contains("不支持")
            || text.contains("无效"))
    {
        return Some(message);
    }
    if matches!(code, 404 | 410) && mentions_model {
        return Some(message);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use bytes::Bytes;

    fn http_failure(status: u16, body: &str) -> UpstreamFailure {
        UpstreamFailure::Http {
            status: StatusCode::from_u16(status).unwrap(),
            body: Bytes::from(body.to_string()),
            headers: Vec::new(),
            forward_headers: Vec::new(),
        }
    }

    #[test]
    fn detects_model_not_found_and_deprecated_errors() {
        assert!(detect_model_deprecation(&http_failure(
            404,
            r#"{"error":{"message":"The model `gpt-4o` does not exist"}}"#
        ))
        .is_some());
        assert!(detect_model_deprecation(&http_failure(
            400,
            r#"{"error":{"message":"The model foo has been deprecated. Use bar instead."}}"#
        ))
        .is_some());
        assert!(detect_model_deprecation(&http_failure(
            400,
            r#"{"error":{"code":"model_not_found","message":"no access"}}"#
        ))
        .is_some());
        assert!(detect_model_deprecation(&http_failure(
            404,
            r#"{"error":{"message":"模型不存在"}}"#
        ))
        .is_some());
    }

    #[test]
    fn ignores_unrelated_or_transient_errors() {
        assert!(detect_model_deprecation(&http_failure(404, r#"{"error":"Not Found"}"#)).is_none());
        assert!(detect_model_deprecation(&http_failure(
            401,
            r#"{"error":{"message":"model_not_found"}}"#
        ))
        .is_none());
        assert!(detect_model_deprecation(&http_failure(
            500,
            r#"{"error":{"message":"model_not_found"}}"#
        ))
        .is_none());
        assert!(detect_model_deprecation(&http_failure(
            429,
            r#"{"error":{"message":"model does not exist"}}"#
        ))
        .is_none());
        assert!(detect_model_deprecation(&http_failure(
            400,
            r#"{"error":{"message":"invalid temperature"}}"#
        ))
        .is_none());
        assert!(detect_model_deprecation(&UpstreamFailure::Transport {
            message: "timeout".into(),
            timeout: true,
        })
        .is_none());
    }

    #[test]
    fn store_persists_prunes_and_clears() {
        let dir = tempfile::tempdir().unwrap();
        let path = store_path_in(dir.path());
        let store = DelistedModelStore::load(path.clone());
        assert!(store.mark("a", "供应商A", "m1", "model not found", Some(404), 1_000));
        assert!(!store.mark("a", "供应商A", "m1", "still missing", Some(404), 2_000));
        assert!(store.is_active("a", "m1", 2_000));
        let active = store.active(2_000);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].reason, "still missing");
        assert_eq!(active[0].expires_at_ms, 2_000 + DELIST_TTL_MS);

        let reloaded = DelistedModelStore::load(path.clone());
        assert!(reloaded.is_active("a", "m1", 2_000));

        // 过期后自动清理并持久化
        assert!(!reloaded.is_active("a", "m1", 2_000 + DELIST_TTL_MS + 1));
        assert!(DelistedModelStore::load(path.clone()).active(2_000 + DELIST_TTL_MS + 1).is_empty());

        assert!(reloaded.mark("b", "供应商B", "m2", "deprecated", Some(400), 5_000));
        assert!(reloaded.clear("b", "m2"));
        assert!(!reloaded.clear("b", "m2"));
        assert!(DelistedModelStore::load(path).active(5_000).is_empty());
    }
}
