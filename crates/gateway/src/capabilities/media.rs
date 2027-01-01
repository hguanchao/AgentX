//! Image generation, video jobs and speech-to-text/text-to-speech adapters.

use std::time::{Duration, SystemTime};

use agentx_config::{AppConfig, CapabilityTarget, ProviderConfig};
use axum::body::Body;
use axum::extract::{Multipart, Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    all_providers, capability_value, inspect_outbound, media_dir, openai_media_url,
    provider_auth_headers, provider_media_base, record_capability_usage, request_timeout,
    resolve_model, CapError, ResolvedModel,
};
use crate::AppState;

const MAX_DOWNLOAD_BYTES: usize = 32 * 1024 * 1024;
const MAX_VIDEO_BYTES: usize = 256 * 1024 * 1024;
const MEDIA_RETENTION_MS: u64 = 24 * 3600 * 1000;
const VIDEO_JOB_RETENTION_MS: i64 = 7 * 24 * 3600 * 1000;

fn ensure_openai_media_provider(provider: &ProviderConfig) -> Result<(), CapError> {
    match provider.protocol {
        agentx_core::Protocol::OpenAi | agentx_core::Protocol::Responses => Ok(()),
        agentx_core::Protocol::Gemini => Err(CapError::bad_request(
            "该能力暂不支持 Gemini 原生协议，请选择 OpenAI 兼容协议的自定义供应商",
        )),
        agentx_core::Protocol::Anthropic => Err(CapError::bad_request(
            "该能力暂不支持 Anthropic 协议，请选择 OpenAI 兼容协议的自定义供应商",
        )),
    }
}

fn resolve_requested_target(
    providers: &[ProviderConfig],
    requested: Option<&str>,
) -> Option<CapabilityTarget> {
    let raw = requested?.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.contains('/') {
        return Some(CapabilityTarget::Model(raw.to_string()));
    }
    if providers
        .iter()
        .any(|provider| provider.enabled && provider.models.iter().any(|model| model == raw))
    {
        return Some(CapabilityTarget::Model(raw.to_string()));
    }
    for provider in providers.iter().filter(|provider| provider.enabled) {
        if provider.models.iter().any(|model| model == raw) {
            return Some(CapabilityTarget::Model(capability_value(provider, raw)));
        }
    }
    for provider in providers.iter().filter(|provider| {
        provider.enabled && provider.auth_mode != agentx_config::AuthMode::Subscription
    }) {
        if provider.available_models.iter().any(|model| model == raw) {
            return Some(CapabilityTarget::Model(capability_value(provider, raw)));
        }
    }
    Some(CapabilityTarget::Model(raw.to_string()))
}

async fn resolve_media_model(
    state: &AppState,
    cfg: &AppConfig,
    requested: Option<&str>,
    configured: &CapabilityTarget,
    capability: &str,
    label: &str,
) -> Result<ResolvedModel, CapError> {
    let providers = all_providers(state, cfg).await;
    let target = match resolve_requested_target(&providers, requested) {
        Some(target) => target,
        None => configured.clone(),
    };
    let resolved = resolve_model(state, cfg, &providers, &target, capability, label).await?;
    ensure_openai_media_provider(&resolved.provider)?;
    Ok(resolved)
}

fn headers_vec(headers: &[(String, String)]) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (name, value) in headers {
        if let (Ok(name), Ok(value)) = (
            header::HeaderName::from_bytes(name.as_bytes()),
            header::HeaderValue::from_str(value),
        ) {
            out.insert(name, value);
        }
    }
    out
}

async fn read_limited_bytes(response: reqwest::Response, limit: usize) -> Result<Vec<u8>, String> {
    if let Some(len) = response.content_length() {
        if len as usize > limit {
            return Err(format!("响应超过 {}MB 限制", limit / 1024 / 1024));
        }
    }
    let mut stream = response.bytes_stream();
    use futures_util::StreamExt;
    let mut out = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|err| err.to_string())?;
        if out.len() + chunk.len() > limit {
            return Err(format!("响应超过 {}MB 限制", limit / 1024 / 1024));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Files and jobs
// ---------------------------------------------------------------------------

fn valid_media_rel(rel: &str) -> bool {
    !rel.is_empty()
        && rel.len() <= 240
        && rel.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
        })
}

fn save_media_bytes(
    state: &AppState,
    folder: &str,
    bytes: &[u8],
    ext: &str,
) -> Result<String, CapError> {
    let dir = media_dir(state).join(folder);
    std::fs::create_dir_all(&dir)
        .map_err(|err| CapError::bad_gateway(format!("创建媒体目录失败：{err}")))?;
    let name = format!("{}.{ext}", uuid::Uuid::new_v4().simple());
    let path = dir.join(&name);
    std::fs::write(&path, bytes)
        .map_err(|err| CapError::bad_gateway(format!("保存媒体文件失败：{err}")))?;
    prune_media_dir(&dir);
    Ok(format!("{folder}/{name}"))
}

fn prune_media_dir(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let mut files: Vec<(u64, std::path::PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file() {
                return None;
            }
            let modified = entry
                .metadata()
                .ok()?
                .modified()
                .ok()?
                .duration_since(SystemTime::UNIX_EPOCH)
                .ok()?
                .as_millis() as u64;
            Some((modified, path))
        })
        .collect();
    files.sort_by_key(|(modified, _)| *modified);
    let overflow = files.len().saturating_sub(300);
    for (index, (modified, path)) in files.into_iter().enumerate() {
        if index < overflow || now.saturating_sub(modified) > MEDIA_RETENTION_MS {
            let _ = std::fs::remove_file(path);
        } else {
            break;
        }
    }
}

// ---------------------------------------------------------------------------
// Image generation
// ---------------------------------------------------------------------------

pub(crate) struct GeneratedImage {
    pub b64: Option<String>,
    pub url: Option<String>,
    pub mime: Option<String>,
}

pub(crate) struct ImageGeneration {
    pub model: String,
    pub images: Vec<GeneratedImage>,
    pub raw: Value,
}

pub(crate) async fn generate_image(
    state: &AppState,
    cfg: &AppConfig,
    requested_model: Option<&str>,
    prompt: &str,
    size: Option<&str>,
    n: Option<u32>,
    response_format: Option<&str>,
) -> Result<ImageGeneration, CapError> {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Err(CapError::bad_request("prompt 不能为空"));
    }
    let resolved = resolve_media_model(
        state,
        cfg,
        requested_model,
        &cfg.capabilities.image,
        "image_generation",
        "生图模型",
    )
    .await?;
    let base = provider_media_base(&resolved.provider)?;
    let url = openai_media_url(base, "/images/generations");
    let size_value = size
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let configured = cfg.capabilities.image_resolution.trim();
            (!configured.is_empty() && !configured.eq_ignore_ascii_case("auto"))
                .then(|| configured.to_string())
        });
    let mut body = json!({
        "model": resolved.target.upstream_model,
        "prompt": prompt,
        "n": n.unwrap_or(1).clamp(1, 8),
    });
    if let Some(size) = size_value {
        body["size"] = Value::String(size);
    }
    if let Some(format) = response_format
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        body["response_format"] = Value::String(format.to_string());
    }
    agentx_core::codec::apply_extra_body(&mut body, &resolved.provider.extra_body);
    let security = inspect_outbound(state, cfg, &resolved.provider.id, &mut body)?;
    let _ = security;
    let headers = provider_auth_headers(state, &resolved.provider);
    let started = std::time::Instant::now();
    let response = state
        .inner
        .http
        .post(&url)
        .headers(headers_vec(&headers))
        .timeout(request_timeout(
            cfg,
            Some(cfg.capabilities.image_timeout_secs),
        ))
        .json(&body)
        .send()
        .await
        .map_err(|err| CapError::bad_gateway(format!("请求生图上游失败：{err}")))?;
    let status = response.status();
    let bytes = response
        .bytes()
        .await
        .map_err(|err| CapError::bad_gateway(format!("读取生图响应失败：{err}")))?;
    if !status.is_success() {
        let message = agentx_core::codec::extract_upstream_error_message(&bytes);
        record_capability_usage(
            state,
            "image",
            &resolved.provider.id,
            &resolved.value,
            started,
            status.as_u16(),
            Some(&message),
        )
        .await;
        return Err(CapError::bad_gateway(format!(
            "上游生图失败 HTTP {status}：{message}"
        )));
    }
    record_capability_usage(
        state,
        "image",
        &resolved.provider.id,
        &resolved.value,
        started,
        status.as_u16(),
        None,
    )
    .await;
    let raw: Value = serde_json::from_slice(&bytes)
        .map_err(|err| CapError::bad_gateway(format!("解析生图响应失败：{err}")))?;
    let mut images = Vec::new();
    if let Some(items) = raw.get("data").and_then(Value::as_array) {
        for item in items {
            let b64 = item
                .get("b64_json")
                .and_then(Value::as_str)
                .map(str::to_string);
            let url = item.get("url").and_then(Value::as_str).map(str::to_string);
            if b64.is_some() || url.is_some() {
                images.push(GeneratedImage {
                    b64,
                    url,
                    mime: item
                        .get("mime_type")
                        .or_else(|| item.get("mimeType"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                });
            }
        }
    }
    if images.is_empty() {
        return Err(CapError::bad_gateway("上游生图响应中没有图片"));
    }
    Ok(ImageGeneration {
        model: resolved.value,
        images,
        raw,
    })
}

pub async fn openai_images(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, CapError> {
    let cfg = state.config_snapshot().await;
    let prompt = body
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .map(str::to_string);
    let size = body.get("size").and_then(Value::as_str);
    let n = body
        .get("n")
        .and_then(Value::as_u64)
        .map(|value| value as u32);
    let format = body.get("response_format").and_then(Value::as_str);
    let result = generate_image(&state, &cfg, model.as_deref(), &prompt, size, n, format).await?;
    Ok(Json(result.raw))
}

/// Resolves one generated image into local bytes and MIME type.
pub(crate) async fn download_image(
    state: &AppState,
    image: &GeneratedImage,
) -> Result<(Vec<u8>, String), CapError> {
    if let Some(b64) = &image.b64 {
        let data = b64.split_once(',').map(|(_, data)| data).unwrap_or(b64);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data.trim())
            .map_err(|err| CapError::bad_gateway(format!("生图响应 base64 无效：{err}")))?;
        let mime = image
            .mime
            .clone()
            .unwrap_or_else(|| "image/png".to_string());
        return Ok((bytes, mime));
    }
    let url = image
        .url
        .as_deref()
        .ok_or_else(|| CapError::bad_gateway("生图响应缺少图片数据"))?;
    let response = state
        .inner
        .http
        .get(url)
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .map_err(|err| CapError::bad_gateway(format!("下载生成图片失败：{err}")))?;
    if !response.status().is_success() {
        return Err(CapError::bad_gateway(format!(
            "下载生成图片失败 HTTP {}",
            response.status()
        )));
    }
    let header_mime = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(str::trim)
        .filter(|value| value.starts_with("image/"))
        .map(str::to_string);
    let bytes = read_limited_bytes(response, MAX_DOWNLOAD_BYTES)
        .await
        .map_err(CapError::bad_gateway)?;
    let mime = image
        .mime
        .clone()
        .or(header_mime)
        .unwrap_or_else(|| "image/png".to_string());
    Ok((bytes, mime))
}

pub(crate) fn image_ext(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "png",
    }
}

pub(crate) async fn mcp_generate_image(
    state: &AppState,
    cfg: &AppConfig,
    args: &Value,
) -> Result<Vec<Value>, CapError> {
    let prompt = args
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let model = args.get("model").and_then(Value::as_str);
    let size = args.get("size").and_then(Value::as_str);
    let n = args.get("n").and_then(Value::as_u64).map(|v| v as u32);
    let result = generate_image(state, cfg, model, prompt, size, n, None).await?;
    let mut content = Vec::new();
    let mut notes = Vec::new();
    for image in &result.images {
        let (bytes, mime) = download_image(state, image).await?;
        let ext = image_ext(&mime);
        let rel = save_media_bytes(state, "images", &bytes, ext)?;
        notes.push(format!(
            "已生成图片：{}\n访问地址（需网关 API Key）：/v1/media/{}\n模型：{}",
            rel, rel, result.model
        ));
        let compact = base64::engine::general_purpose::STANDARD.encode(&bytes);
        content.push(json!({
            "type": "image",
            "data": compact,
            "mimeType": mime,
        }));
    }
    content.insert(
        0,
        json!({
            "type": "text",
            "text": format!("由 {} 生成：\n{}", result.model, notes.join("\n")),
        }),
    );
    Ok(content)
}

// ---------------------------------------------------------------------------
// Video generation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VideoJob {
    pub id: String,
    pub provider_id: String,
    pub model: String,
    pub upstream_id: String,
    pub status: String,
    #[serde(default)]
    pub progress: Option<f64>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub file_name: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    #[serde(default)]
    pub prompt: String,
}

fn jobs_path(state: &AppState) -> std::path::PathBuf {
    media_dir(state).join("video-jobs.json")
}

fn load_jobs(state: &AppState) -> Vec<VideoJob> {
    let raw = match std::fs::read_to_string(jobs_path(state)) {
        Ok(raw) => raw,
        Err(_) => return Vec::new(),
    };
    #[derive(Deserialize)]
    struct JobFile {
        #[serde(default)]
        jobs: Vec<VideoJob>,
    }
    serde_json::from_str::<JobFile>(&raw)
        .map(|file| file.jobs)
        .unwrap_or_default()
}

fn save_jobs(state: &AppState, jobs: &[VideoJob]) -> Result<(), CapError> {
    let dir = media_dir(state);
    std::fs::create_dir_all(&dir)
        .map_err(|err| CapError::bad_gateway(format!("创建视频任务目录失败：{err}")))?;
    let now = crate::now_ms();
    let mut bounded: Vec<&VideoJob> = jobs
        .iter()
        .filter(|job| now.saturating_sub(job.created_at_ms) < VIDEO_JOB_RETENTION_MS)
        .collect();
    if bounded.len() > 200 {
        bounded.sort_by_key(|job| job.created_at_ms);
        bounded = bounded.split_off(bounded.len() - 200);
    }
    let body = json!({ "jobs": bounded });
    let path = jobs_path(state);
    let tmp = dir.join("video-jobs.json.tmp");
    let text = serde_json::to_string_pretty(&body).unwrap_or_else(|_| body.to_string());
    std::fs::write(&tmp, text)
        .map_err(|err| CapError::bad_gateway(format!("保存视频任务失败：{err}")))?;
    std::fs::rename(&tmp, &path)
        .map_err(|err| CapError::bad_gateway(format!("保存视频任务失败：{err}")))?;
    Ok(())
}

fn normalize_video_status(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "completed" | "complete" | "succeeded" | "success" | "ready" | "done" => {
            "completed".to_string()
        }
        "failed" | "error" | "cancelled" | "canceled" | "expired" => "failed".to_string(),
        "processing" | "running" | "in_progress" | "in-progress" => "in_progress".to_string(),
        "queued" | "pending" | "submitted" | "waiting" | "" => "queued".to_string(),
        _ => lower,
    }
}

fn video_state_from_json(value: &Value) -> (String, Option<f64>, Option<String>) {
    let raw = value
        .get("status")
        .or_else(|| value.get("state"))
        .and_then(Value::as_str)
        .unwrap_or("queued");
    let status = normalize_video_status(raw);
    let progress = value.get("progress").and_then(Value::as_f64).or_else(|| {
        value
            .get("progress")
            .and_then(Value::as_u64)
            .map(|v| v as f64)
    });
    let error = value.get("error").and_then(|err| {
        err.as_str().map(str::to_string).or_else(|| {
            err.get("message")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
    });
    (status, progress, error)
}

pub(crate) async fn create_video_job(
    state: &AppState,
    cfg: &AppConfig,
    requested_model: Option<&str>,
    prompt: &str,
    size: Option<&str>,
    seconds: Option<u32>,
) -> Result<VideoJob, CapError> {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Err(CapError::bad_request("prompt 不能为空"));
    }
    let resolved = resolve_media_model(
        state,
        cfg,
        requested_model,
        &cfg.capabilities.video,
        "video_generation",
        "视频生成模型",
    )
    .await?;
    let base = provider_media_base(&resolved.provider)?;
    let url = openai_media_url(base, "/videos");
    let mut body = json!({
        "model": resolved.target.upstream_model,
        "prompt": prompt,
    });
    if let Some(size) = size.map(str::trim).filter(|value| !value.is_empty()) {
        body["size"] = Value::String(size.to_string());
    }
    if let Some(seconds) = seconds.filter(|value| (1..=120).contains(value)) {
        body["seconds"] = Value::String(seconds.to_string());
    }
    agentx_core::codec::apply_extra_body(&mut body, &resolved.provider.extra_body);
    inspect_outbound(state, cfg, &resolved.provider.id, &mut body)?;
    let headers = provider_auth_headers(state, &resolved.provider);
    let started = std::time::Instant::now();
    let response = state
        .inner
        .http
        .post(&url)
        .headers(headers_vec(&headers))
        .timeout(Duration::from_secs(120))
        .json(&body)
        .send()
        .await
        .map_err(|err| CapError::bad_gateway(format!("请求视频上游失败：{err}")))?;
    let status = response.status();
    let bytes = response.bytes().await.unwrap_or_default();
    if !status.is_success() {
        let message = agentx_core::codec::extract_upstream_error_message(&bytes);
        record_capability_usage(
            state,
            "video",
            &resolved.provider.id,
            &resolved.value,
            started,
            status.as_u16(),
            Some(&message),
        )
        .await;
        return Err(CapError::bad_gateway(format!(
            "上游视频生成失败 HTTP {status}：{message}"
        )));
    }
    record_capability_usage(
        state,
        "video",
        &resolved.provider.id,
        &resolved.value,
        started,
        status.as_u16(),
        None,
    )
    .await;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|err| CapError::bad_gateway(format!("解析视频响应失败：{err}")))?;
    let upstream_id = value
        .get("id")
        .or_else(|| value.get("task_id"))
        .or_else(|| value.get("taskId"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| CapError::bad_gateway("视频上游响应缺少任务 ID"))?;
    let (job_status, progress, error) = video_state_from_json(&value);
    let now = crate::now_ms();
    let job = VideoJob {
        id: format!("video-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]),
        provider_id: resolved.provider.id.clone(),
        model: resolved.value.clone(),
        upstream_id,
        status: job_status,
        progress,
        error,
        file_name: None,
        created_at_ms: now,
        updated_at_ms: now,
        prompt: prompt.to_string(),
    };
    let _guard = state.inner.capabilities.media_lock.lock().await;
    let mut jobs = load_jobs(state);
    jobs.push(job.clone());
    save_jobs(state, &jobs)?;
    Ok(job)
}

fn find_provider<'a>(cfg: &'a AppConfig, id: &str) -> Option<&'a ProviderConfig> {
    cfg.providers.iter().find(|provider| provider.id == id)
}

async fn poll_video_job(state: &AppState, cfg: &AppConfig, id: &str) -> Result<VideoJob, CapError> {
    let job = {
        let _guard = state.inner.capabilities.media_lock.lock().await;
        load_jobs(state)
            .into_iter()
            .find(|job| job.id == id)
            .ok_or_else(|| CapError::not_found("视频任务不存在"))?
    };
    if job.status == "completed" || job.status == "failed" {
        return Ok(job);
    }
    let provider = find_provider(cfg, &job.provider_id)
        .ok_or_else(|| CapError::unavailable("视频任务对应的供应商已不存在"))?;
    let base = provider_media_base(provider)?;
    let url = openai_media_url(base, &format!("/videos/{}", job.upstream_id));
    let headers = provider_auth_headers(state, provider);
    let response = state
        .inner
        .http
        .get(&url)
        .headers(headers_vec(&headers))
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|err| CapError::bad_gateway(format!("查询视频任务失败：{err}")))?;
    let status = response.status();
    let bytes = response.bytes().await.unwrap_or_default();
    if !status.is_success() {
        let message = agentx_core::codec::extract_upstream_error_message(&bytes);
        return Err(CapError::bad_gateway(format!(
            "查询视频任务失败 HTTP {status}：{message}"
        )));
    }
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|err| CapError::bad_gateway(format!("解析视频状态失败：{err}")))?;
    let (job_status, progress, error) = video_state_from_json(&value);
    let mut updated = job.clone();
    updated.status = job_status;
    if progress.is_some() {
        updated.progress = progress;
    }
    updated.error = error;
    updated.updated_at_ms = crate::now_ms();
    let _guard = state.inner.capabilities.media_lock.lock().await;
    let mut jobs = load_jobs(state);
    if let Some(slot) = jobs.iter_mut().find(|item| item.id == id) {
        *slot = updated.clone();
    }
    save_jobs(state, &jobs)?;
    Ok(updated)
}

async fn ensure_video_downloaded(
    state: &AppState,
    cfg: &AppConfig,
    job: &VideoJob,
) -> Result<(VideoJob, String), CapError> {
    if let Some(name) = &job.file_name {
        if valid_media_rel(name) && media_dir(state).join(name).is_file() {
            return Ok((job.clone(), name.clone()));
        }
    }
    if job.status != "completed" {
        return Err(CapError::bad_request(format!(
            "视频任务尚未完成（当前状态：{}）",
            job.status
        )));
    }
    let provider = find_provider(cfg, &job.provider_id)
        .ok_or_else(|| CapError::unavailable("视频任务对应的供应商已不存在"))?;
    let base = provider_media_base(provider)?;
    let url = openai_media_url(base, &format!("/videos/{}/content", job.upstream_id));
    let headers = provider_auth_headers(state, provider);
    let response = state
        .inner
        .http
        .get(&url)
        .headers(headers_vec(&headers))
        .timeout(Duration::from_secs(600))
        .send()
        .await
        .map_err(|err| CapError::bad_gateway(format!("下载视频失败：{err}")))?;
    let status = response.status();
    if !status.is_success() {
        let bytes = response.bytes().await.unwrap_or_default();
        let message = agentx_core::codec::extract_upstream_error_message(&bytes);
        return Err(CapError::bad_gateway(format!(
            "下载视频失败 HTTP {status}：{message}"
        )));
    }
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let bytes = read_limited_bytes(response, MAX_VIDEO_BYTES)
        .await
        .map_err(CapError::bad_gateway)?;
    let ext = if content_type.contains("webm") {
        "webm"
    } else if content_type.contains("quicktime") {
        "mov"
    } else {
        "mp4"
    };
    // Some OpenAI-compatible relays return a JSON descriptor containing a URL.
    if content_type.contains("json") || bytes.starts_with(b"{") {
        if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
            if let Some(download_url) = value
                .get("url")
                .or_else(|| value.get("video_url"))
                .and_then(Value::as_str)
            {
                let response = state
                    .inner
                    .http
                    .get(download_url)
                    .timeout(Duration::from_secs(600))
                    .send()
                    .await
                    .map_err(|err| CapError::bad_gateway(format!("下载视频失败：{err}")))?;
                if !response.status().is_success() {
                    return Err(CapError::bad_gateway(format!(
                        "下载视频失败 HTTP {}",
                        response.status()
                    )));
                }
                let bytes = read_limited_bytes(response, MAX_VIDEO_BYTES)
                    .await
                    .map_err(CapError::bad_gateway)?;
                let rel = save_media_bytes(state, "videos", &bytes, ext)?;
                return update_job_file(state, &job.id, rel, job.clone()).await;
            }
        }
    }
    let rel = save_media_bytes(state, "videos", &bytes, ext)?;
    update_job_file(state, &job.id, rel, job.clone()).await
}

async fn update_job_file(
    state: &AppState,
    id: &str,
    rel: String,
    mut job: VideoJob,
) -> Result<(VideoJob, String), CapError> {
    job.file_name = Some(rel.clone());
    job.updated_at_ms = crate::now_ms();
    let _guard = state.inner.capabilities.media_lock.lock().await;
    let mut jobs = load_jobs(state);
    if let Some(slot) = jobs.iter_mut().find(|item| item.id == id) {
        *slot = job.clone();
    }
    save_jobs(state, &jobs)?;
    Ok((job, rel))
}

pub(crate) fn video_job_json(job: &VideoJob) -> Value {
    json!({
        "id": job.id,
        "object": "video",
        "status": job.status,
        "progress": job.progress,
        "error": job.error,
        "model": job.model,
        "created_at": job.created_at_ms / 1000,
        "file": job.file_name.as_ref().map(|name| format!("/v1/media/{name}")),
    })
}

pub async fn create_video(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, CapError> {
    let cfg = state.config_snapshot().await;
    let prompt = body
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let model = body.get("model").and_then(Value::as_str);
    let size = body.get("size").and_then(Value::as_str);
    let seconds = body
        .get("seconds")
        .or_else(|| body.get("duration"))
        .and_then(|value| {
            value
                .as_u64()
                .or_else(|| value.as_str().and_then(|text| text.parse::<u64>().ok()))
        })
        .map(|value| value as u32);
    let job = create_video_job(&state, &cfg, model, prompt, size, seconds).await?;
    Ok(Json(video_job_json(&job)))
}

pub async fn get_video(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, CapError> {
    let cfg = state.config_snapshot().await;
    let job = poll_video_job(&state, &cfg, &id).await?;
    Ok(Json(video_job_json(&job)))
}

pub async fn get_video_content(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, CapError> {
    let cfg = state.config_snapshot().await;
    let job = poll_video_job(&state, &cfg, &id).await?;
    let (_, rel) = ensure_video_downloaded(&state, &cfg, &job).await?;
    serve_media_file(&state, &rel)
}

pub(crate) async fn mcp_generate_video(
    state: &AppState,
    cfg: &AppConfig,
    args: &Value,
) -> Result<String, CapError> {
    let prompt = args
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let model = args.get("model").and_then(Value::as_str);
    let size = args.get("size").and_then(Value::as_str);
    let seconds = args
        .get("seconds")
        .or_else(|| args.get("duration"))
        .and_then(Value::as_u64)
        .map(|value| value as u32);
    let job = create_video_job(state, cfg, model, prompt, size, seconds).await?;
    Ok(format!(
        "视频任务已创建\n任务 ID：{}\n状态：{}\n模型：{}\n稍后调用 generation_result 查询结果",
        job.id, job.status, job.model
    ))
}

pub(crate) async fn mcp_generation_result(
    state: &AppState,
    cfg: &AppConfig,
    args: &Value,
) -> Result<Value, CapError> {
    let job_id = args
        .get("jobId")
        .or_else(|| args.get("job_id"))
        .or_else(|| args.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| CapError::bad_request("generation_result 需要提供 jobId"))?;
    let wait_secs = args
        .get("waitSeconds")
        .or_else(|| args.get("wait_seconds"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(120);
    let deadline = std::time::Instant::now() + Duration::from_secs(wait_secs);
    loop {
        let job = poll_video_job(state, cfg, job_id).await?;
        if job.status == "completed" {
            let (job, rel) = ensure_video_downloaded(state, cfg, &job).await?;
            let text = format!(
                "视频生成完成\n任务 ID：{}\n本地文件：{}\n访问地址（需网关 API Key）：/v1/media/{}\n模型：{}",
                job.id,
                media_dir(state).join(&rel).display(),
                rel,
                job.model
            );
            return Ok(json!({
                "content": [{ "type": "text", "text": text }],
                "structuredContent": {
                    "jobId": job.id,
                    "status": job.status,
                    "file": format!("/v1/media/{rel}"),
                    "model": job.model,
                }
            }));
        }
        if job.status == "failed" {
            let message = job
                .error
                .clone()
                .unwrap_or_else(|| "视频生成失败".to_string());
            return Ok(json!({
                "isError": true,
                "content": [{ "type": "text", "text": format!("视频生成失败：{message}") }],
            }));
        }
        if std::time::Instant::now() >= deadline {
            return Ok(json!({
                "content": [{
                    "type": "text",
                    "text": format!(
                        "视频任务进行中\n任务 ID：{}\n状态：{}\n进度：{}",
                        job.id,
                        job.status,
                        job.progress.map(|p| format!("{:.0}%", p)).unwrap_or_else(|| "未知".into())
                    )
                }],
                "structuredContent": {
                    "jobId": job.id,
                    "status": job.status,
                    "progress": job.progress,
                }
            }));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

// ---------------------------------------------------------------------------
// Speech
// ---------------------------------------------------------------------------

pub async fn audio_transcriptions(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<Response, CapError> {
    let cfg = state.config_snapshot().await;
    let mut model: Option<String> = None;
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut file: Option<(String, String, Vec<u8>)> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|err| CapError::bad_request(format!("解析上传音频失败：{err}")))?
    {
        let name = field.name().unwrap_or_default().to_string();
        if name == "file" {
            let filename = field.file_name().unwrap_or("audio.mp3").to_string();
            let content_type = field
                .content_type()
                .unwrap_or("application/octet-stream")
                .to_string();
            let bytes = field
                .bytes()
                .await
                .map_err(|err| CapError::bad_request(format!("读取上传音频失败：{err}")))?;
            file = Some((filename, content_type, bytes.to_vec()));
        } else {
            let text = field
                .text()
                .await
                .map_err(|err| CapError::bad_request(format!("读取表单字段失败：{err}")))?;
            if name == "model" {
                model = Some(text);
            } else {
                fields.push((name, text));
            }
        }
    }
    let Some((filename, content_type, bytes)) = file else {
        return Err(CapError::bad_request("缺少音频文件字段 file"));
    };
    let resolved = resolve_media_model(
        &state,
        &cfg,
        model.as_deref(),
        &cfg.capabilities.speech_to_text,
        "speech_to_text",
        "语音转文字模型",
    )
    .await?;
    let base = provider_media_base(&resolved.provider)?;
    let url = openai_media_url(base, "/audio/transcriptions");
    let headers = provider_auth_headers(&state, &resolved.provider);
    let mut form = reqwest::multipart::Form::new().part(
        "file",
        reqwest::multipart::Part::bytes(bytes)
            .file_name(filename)
            .mime_str(&content_type)
            .map_err(|err| CapError::bad_request(format!("音频类型无效：{err}")))?,
    );
    let upstream_model = resolved.target.upstream_model.clone();
    form = form.text("model", upstream_model);
    for (name, value) in fields {
        form = form.text(name, value);
    }
    let started = std::time::Instant::now();
    let response = state
        .inner
        .http
        .post(&url)
        .headers(headers_vec(&headers))
        .timeout(request_timeout(&cfg, None))
        .multipart(form)
        .send()
        .await
        .map_err(|err| CapError::bad_gateway(format!("请求语音转文字上游失败：{err}")))?;
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("application/json")
        .to_string();
    let bytes = response.bytes().await.unwrap_or_default();
    record_capability_usage(
        &state,
        "speech",
        &resolved.provider.id,
        &resolved.value,
        started,
        status.as_u16(),
        (!status.is_success())
            .then(|| agentx_core::codec::extract_upstream_error_message(&bytes))
            .as_deref(),
    )
    .await;
    if !status.is_success() {
        let message = agentx_core::codec::extract_upstream_error_message(&bytes);
        return Err(CapError::bad_gateway(format!(
            "上游语音转文字失败 HTTP {status}：{message}"
        )));
    }
    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()))
}

pub async fn audio_speech(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Response, CapError> {
    let cfg = state.config_snapshot().await;
    let requested_model = body.get("model").and_then(Value::as_str);
    let input = body
        .get("input")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if input.trim().is_empty() {
        return Err(CapError::bad_request("input 不能为空"));
    }
    let resolved = resolve_media_model(
        &state,
        &cfg,
        requested_model,
        &cfg.capabilities.text_to_speech,
        "text_to_speech",
        "文字转语音模型",
    )
    .await?;
    let base = provider_media_base(&resolved.provider)?;
    let url = openai_media_url(base, "/audio/speech");
    let mut upstream = body.clone();
    if let Some(obj) = upstream.as_object_mut() {
        obj.insert(
            "model".to_string(),
            Value::String(resolved.target.upstream_model.clone()),
        );
    }
    agentx_core::codec::apply_extra_body(&mut upstream, &resolved.provider.extra_body);
    inspect_outbound(&state, &cfg, &resolved.provider.id, &mut upstream)?;
    let headers = provider_auth_headers(&state, &resolved.provider);
    let started = std::time::Instant::now();
    let response = state
        .inner
        .http
        .post(&url)
        .headers(headers_vec(&headers))
        .timeout(request_timeout(&cfg, None))
        .json(&upstream)
        .send()
        .await
        .map_err(|err| CapError::bad_gateway(format!("请求语音合成上游失败：{err}")))?;
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("audio/mpeg")
        .to_string();
    let bytes = response.bytes().await.unwrap_or_default();
    record_capability_usage(
        &state,
        "speech",
        &resolved.provider.id,
        &resolved.value,
        started,
        status.as_u16(),
        (!status.is_success())
            .then(|| agentx_core::codec::extract_upstream_error_message(&bytes))
            .as_deref(),
    )
    .await;
    if !status.is_success() {
        let message = agentx_core::codec::extract_upstream_error_message(&bytes);
        return Err(CapError::bad_gateway(format!(
            "上游语音合成失败 HTTP {status}：{message}"
        )));
    }
    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()))
}

// ---------------------------------------------------------------------------
// Serving generated media
// ---------------------------------------------------------------------------

pub async fn serve_media(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    match serve_media_file(&state, &name) {
        Ok(response) => response,
        Err(err) => err.into_response(),
    }
}

fn serve_media_file(state: &AppState, name: &str) -> Result<Response, CapError> {
    if !valid_media_rel(name) {
        return Err(CapError::bad_request("无效的媒体文件名"));
    }
    let path = media_dir(state).join(name);
    let bytes = std::fs::read(&path).map_err(|_| CapError::not_found("媒体文件不存在或已过期"))?;
    let content_type = match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "png" => "image/png",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp4" => "video/mp4",
        _ => "application/octet-stream",
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "private, max-age=3600")
        .body(Body::from(bytes))
        .map_err(|err| CapError::bad_gateway(format!("读取媒体文件失败：{err}")))
}
