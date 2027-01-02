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

fn is_workbuddy_virtual(provider: &ProviderConfig) -> bool {
    crate::plugin_bridge::is_workbuddy_virtual(provider)
}

fn is_muse_virtual(provider: &ProviderConfig) -> bool {
    crate::plugin_bridge::is_muse_virtual(provider)
}

fn workbuddy_error_message(bytes: &[u8]) -> String {
    if let Ok(value) = serde_json::from_slice::<Value>(bytes) {
        if let Some(code) = value.get("code") {
            let normalized = match code {
                Value::String(text) => text.trim().to_string(),
                Value::Number(number) => number.to_string(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            if !normalized.is_empty() && normalized != "0" && normalized != "null" {
                let message = value
                    .get("msg")
                    .or_else(|| value.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("error");
                return format!("{message}（code {normalized}）");
            }
        }
        if let Some(message) = value
            .pointer("/error/message")
            .or_else(|| value.get("msg"))
            .or_else(|| value.get("message"))
            .and_then(Value::as_str)
        {
            if !message.trim().is_empty() {
                return message.trim().to_string();
            }
        }
    }
    agentx_core::codec::extract_upstream_error_message(bytes)
}

fn parse_workbuddy_value(bytes: &[u8], provider_name: &str) -> Result<Value, String> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|err| format!("解析 {provider_name} 响应失败：{err}"))?;
    if let Some(code) = value.get("code") {
        let normalized = match code {
            Value::String(text) => text.trim().to_string(),
            Value::Number(number) => number.to_string(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        if !normalized.is_empty() && normalized != "0" && normalized != "null" {
            let message = value
                .get("msg")
                .or_else(|| value.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("error");
            return Err(format!(
                "{provider_name} 返回错误：{message}（code {normalized}）"
            ));
        }
    }
    Ok(value)
}

fn parse_generated_images(raw: &Value) -> Vec<GeneratedImage> {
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
    images
}

fn workbuddy_image_body(
    upstream: &str,
    prompt: &str,
    size: Option<&str>,
    n: Option<u32>,
    response_format: Option<&str>,
) -> Value {
    let gpt = upstream.to_ascii_lowercase().contains("gpt-image");
    let mut body = json!({
        "model": upstream,
        "prompt": prompt,
        "n": n.unwrap_or(1).clamp(1, 8),
    });
    if let Some(size) = size {
        if gpt || !size.eq_ignore_ascii_case("auto") {
            body["size"] = Value::String(size.to_string());
        }
    }
    if gpt {
        if let Some(format) = response_format
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            body["response_format"] = Value::String(format.to_string());
        }
    }
    body
}

fn workbuddy_resolution(size: Option<&str>) -> String {
    let raw = size.map(str::trim).unwrap_or("").to_ascii_lowercase();
    if raw.contains("2160") || raw.contains("4k") {
        return "4K".to_string();
    }
    if raw.contains("1440") || raw.contains("2k") || raw.contains("1080") {
        return "1080P".to_string();
    }
    if raw.contains("720") {
        return "720P".to_string();
    }
    if let Some((width, height)) = raw
        .split_once('x')
        .and_then(|(w, h)| w.parse::<f64>().ok().zip(h.parse::<f64>().ok()))
    {
        if width.min(height) >= 1080.0 {
            return "1080P".to_string();
        }
    }
    "720P".to_string()
}

fn workbuddy_aspect_ratio(size: Option<&str>) -> String {
    let raw = size.map(str::trim).unwrap_or("").to_ascii_lowercase();
    if let Some((width, height)) = raw
        .split_once('x')
        .and_then(|(w, h)| w.parse::<f64>().ok().zip(h.parse::<f64>().ok()))
    {
        if width > 0.0 && height > 0.0 {
            let ratio = width / height;
            if (ratio - 1.0).abs() < 0.08 {
                return "1:1".to_string();
            }
            if ratio > 1.0 {
                return "16:9".to_string();
            }
            return "9:16".to_string();
        }
    }
    "16:9".to_string()
}

fn workbuddy_video_body(
    upstream: &str,
    prompt: &str,
    size: Option<&str>,
    seconds: Option<u32>,
) -> Value {
    json!({
        "prompt": prompt,
        "model": upstream,
        "seconds": seconds.unwrap_or(5).clamp(1, 60),
        "negative_prompt": "",
        "watermark": true,
        "extra_parameters": {
            "resolution": workbuddy_resolution(size),
            "enable_audio": true,
            "aspect_ratio": workbuddy_aspect_ratio(size),
        },
    })
}

fn build_multipart_body(
    boundary: &str,
    fields: &[(String, String)],
    model: &str,
    filename: &str,
    content_type: &str,
    file_bytes: &[u8],
) -> Vec<u8> {
    fn escape(value: &str) -> String {
        value.replace(['"', '\r', '\n'], "'")
    }
    let mut out = Vec::new();
    let push_text = |out: &mut Vec<u8>, name: &str, value: &str| {
        out.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{value}\r\n",
                escape(name)
            )
            .as_bytes(),
        );
    };
    push_text(&mut out, "model", model);
    for (name, value) in fields {
        push_text(&mut out, name, value);
    }
    out.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
            escape(filename),
            content_type
        )
        .as_bytes(),
    );
    out.extend_from_slice(file_bytes);
    out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    out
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
    for provider in providers.iter().filter(|provider| provider.enabled) {
        if provider.available_models.iter().any(|model| model == raw) {
            return Some(CapabilityTarget::Model(capability_value(provider, raw)));
        }
    }
    for provider in providers.iter().filter(|provider| provider.enabled) {
        if let Some((qualified, _)) = provider
            .model_map
            .iter()
            .find(|(_, value)| !value.trim().is_empty() && value.as_str() == raw)
        {
            if provider.models.iter().any(|model| model == qualified) {
                return Some(CapabilityTarget::Model(qualified.clone()));
            }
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
    let size_value = size
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let configured = cfg.capabilities.image_resolution.trim();
            (!configured.is_empty() && !configured.eq_ignore_ascii_case("auto"))
                .then(|| configured.to_string())
        });
    if is_workbuddy_virtual(&resolved.provider) {
        return generate_image_workbuddy(
            state,
            cfg,
            resolved,
            prompt,
            size_value.as_deref(),
            n,
            response_format,
        )
        .await;
    }
    if is_muse_virtual(&resolved.provider) {
        return generate_image_muse(
            state,
            cfg,
            resolved,
            prompt,
            size_value.as_deref(),
            n,
            response_format,
        )
        .await;
    }
    let base = provider_media_base(&resolved.provider)?;
    let url = openai_media_url(base, "/images/generations");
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
    let images = parse_generated_images(&raw);
    if images.is_empty() {
        return Err(CapError::bad_gateway("上游生图响应中没有图片"));
    }
    Ok(ImageGeneration {
        model: resolved.value,
        images,
        raw,
    })
}

async fn generate_image_workbuddy(
    state: &AppState,
    cfg: &AppConfig,
    resolved: ResolvedModel,
    prompt: &str,
    size: Option<&str>,
    n: Option<u32>,
    response_format: Option<&str>,
) -> Result<ImageGeneration, CapError> {
    let provider = resolved.provider.clone();
    let upstream = resolved.target.upstream_model.clone();
    let mut body = workbuddy_image_body(&upstream, prompt, size, n, response_format);
    agentx_core::codec::apply_extra_body(&mut body, &provider.extra_body);
    let _ = inspect_outbound(state, cfg, &provider.id, &mut body)?;
    let payload = serde_json::to_vec(&body)
        .map_err(|err| CapError::bad_request(format!("序列化生图请求失败：{err}")))?;
    let started = std::time::Instant::now();
    let response = crate::plugin_bridge::plugin_fetch(
        state,
        &provider,
        &upstream,
        "POST",
        "images/generations",
        Some("application/json"),
        Some(payload),
    )
    .await
    .map_err(CapError::bad_gateway)?;
    if !response.status.is_success() {
        let message = workbuddy_error_message(&response.body);
        record_capability_usage(
            state,
            "image",
            &provider.id,
            &resolved.value,
            started,
            response.status.as_u16(),
            Some(&message),
        )
        .await;
        return Err(CapError::bad_gateway(format!(
            "上游生图失败 HTTP {}：{message}",
            response.status
        )));
    }
    let value = match parse_workbuddy_value(&response.body, &provider.name) {
        Ok(value) => value,
        Err(message) => {
            record_capability_usage(
                state,
                "image",
                &provider.id,
                &resolved.value,
                started,
                502,
                Some(&message),
            )
            .await;
            return Err(CapError::bad_gateway(message));
        }
    };
    record_capability_usage(
        state,
        "image",
        &provider.id,
        &resolved.value,
        started,
        response.status.as_u16(),
        None,
    )
    .await;
    let raw = if value.get("data").is_some_and(Value::is_object) {
        value.get("data").cloned().unwrap_or(Value::Null)
    } else {
        value
    };
    let images = parse_generated_images(&raw);
    if images.is_empty() {
        return Err(CapError::bad_gateway("上游生图响应中没有图片"));
    }
    Ok(ImageGeneration {
        model: resolved.value,
        images,
        raw,
    })
}

/// Muse（muse2api）生图：经插件宿主把 OpenAI Images 兼容请求转发到 muse2api
/// `/v1/images/generations`（同步返回 `data[].url` 或 `b64_json`）。
async fn generate_image_muse(
    state: &AppState,
    cfg: &AppConfig,
    resolved: ResolvedModel,
    prompt: &str,
    size: Option<&str>,
    n: Option<u32>,
    response_format: Option<&str>,
) -> Result<ImageGeneration, CapError> {
    let provider = resolved.provider.clone();
    let upstream = resolved.target.upstream_model.clone();
    let mut body = json!({
        "model": upstream,
        "prompt": prompt,
        "n": n.unwrap_or(1).clamp(1, 8),
    });
    if let Some(size) = size.map(str::trim).filter(|value| !value.is_empty()) {
        body["size"] = Value::String(size.to_string());
    }
    if let Some(format) = response_format
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        body["response_format"] = Value::String(format.to_string());
    }
    agentx_core::codec::apply_extra_body(&mut body, &provider.extra_body);
    let _ = inspect_outbound(state, cfg, &provider.id, &mut body)?;
    let payload = serde_json::to_vec(&body)
        .map_err(|err| CapError::bad_request(format!("序列化生图请求失败：{err}")))?;
    let started = std::time::Instant::now();
    let response = crate::plugin_bridge::plugin_fetch(
        state,
        &provider,
        &resolved.value,
        "POST",
        "images/generations",
        Some("application/json"),
        Some(payload),
    )
    .await
    .map_err(CapError::bad_gateway)?;
    if !response.status.is_success() {
        let message = agentx_core::codec::extract_upstream_error_message(&response.body);
        record_capability_usage(
            state,
            "image",
            &provider.id,
            &resolved.value,
            started,
            response.status.as_u16(),
            Some(&message),
        )
        .await;
        return Err(CapError::bad_gateway(format!(
            "上游生图失败 HTTP {}：{message}",
            response.status
        )));
    }
    record_capability_usage(
        state,
        "image",
        &provider.id,
        &resolved.value,
        started,
        response.status.as_u16(),
        None,
    )
    .await;
    let raw: Value = serde_json::from_slice(&response.body)
        .map_err(|err| CapError::bad_gateway(format!("解析生图响应失败：{err}")))?;
    let images = parse_generated_images(&raw);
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
    #[serde(default)]
    pub download_url: Option<String>,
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
    if is_workbuddy_virtual(&resolved.provider) {
        return create_workbuddy_video_job(state, resolved, prompt, size, seconds).await;
    }
    if is_muse_virtual(&resolved.provider) {
        return create_muse_video_job(state, cfg, resolved, prompt, size, seconds).await;
    }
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
        download_url: None,
        created_at_ms: now,
        updated_at_ms: now,
        prompt: prompt.to_string(),
    };
    store_video_job(state, job).await
}

async fn store_video_job(state: &AppState, job: VideoJob) -> Result<VideoJob, CapError> {
    let _guard = state.inner.capabilities.media_lock.lock().await;
    let mut jobs = load_jobs(state);
    jobs.push(job.clone());
    save_jobs(state, &jobs)?;
    Ok(job)
}

async fn create_workbuddy_video_job(
    state: &AppState,
    resolved: ResolvedModel,
    prompt: &str,
    size: Option<&str>,
    seconds: Option<u32>,
) -> Result<VideoJob, CapError> {
    let provider = resolved.provider.clone();
    let upstream = resolved.target.upstream_model.clone();
    let body = workbuddy_video_body(&upstream, prompt, size, seconds);
    let payload = serde_json::to_vec(&body)
        .map_err(|err| CapError::bad_request(format!("序列化视频请求失败：{err}")))?;
    let started = std::time::Instant::now();
    let response = crate::plugin_bridge::plugin_fetch(
        state,
        &provider,
        &upstream,
        "POST",
        "videos/generations",
        Some("application/json"),
        Some(payload),
    )
    .await
    .map_err(|err| CapError::bad_gateway(format!("调用视频上游失败：{err}")))?;
    if !response.status.is_success() {
        let message = workbuddy_error_message(&response.body);
        record_capability_usage(
            state,
            "video",
            &provider.id,
            &resolved.value,
            started,
            response.status.as_u16(),
            Some(&message),
        )
        .await;
        return Err(CapError::bad_gateway(format!(
            "上游视频生成失败 HTTP {}：{message}",
            response.status
        )));
    }
    let value = match parse_workbuddy_value(&response.body, &provider.name) {
        Ok(value) => value,
        Err(message) => {
            record_capability_usage(
                state,
                "video",
                &provider.id,
                &resolved.value,
                started,
                502,
                Some(&message),
            )
            .await;
            return Err(CapError::bad_gateway(message));
        }
    };
    record_capability_usage(
        state,
        "video",
        &provider.id,
        &resolved.value,
        started,
        response.status.as_u16(),
        None,
    )
    .await;
    let data = value
        .get("data")
        .filter(|data| data.is_object())
        .ok_or_else(|| CapError::bad_gateway("视频上游响应缺少 data"))?;
    let id = data
        .get("id")
        .and_then(|id| match id {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .ok_or_else(|| CapError::bad_gateway("视频上游响应缺少任务 ID"))?;
    let now = crate::now_ms();
    let job = VideoJob {
        id: format!("video-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]),
        provider_id: provider.id.clone(),
        model: resolved.value.clone(),
        upstream_id: id,
        status: "queued".to_string(),
        progress: None,
        error: None,
        file_name: None,
        download_url: None,
        created_at_ms: now,
        updated_at_ms: now,
        prompt: prompt.to_string(),
    };
    store_video_job(state, job).await
}

/// Muse（muse2api）视频任务：经插件宿主调用 muse2api `POST /v1/videos`，
/// 任务状态与成片下载由 muse2api 的 `/v1/videos/{id}`、`/content` 接口提供。
async fn create_muse_video_job(
    state: &AppState,
    cfg: &AppConfig,
    resolved: ResolvedModel,
    prompt: &str,
    size: Option<&str>,
    seconds: Option<u32>,
) -> Result<VideoJob, CapError> {
    let provider = resolved.provider.clone();
    let upstream = resolved.target.upstream_model.clone();
    let mut body = json!({
        "model": upstream,
        "prompt": prompt,
    });
    if let Some(size) = size.map(str::trim).filter(|value| !value.is_empty()) {
        body["size"] = Value::String(size.to_string());
    }
    if let Some(seconds) = seconds.filter(|value| (1..=120).contains(value)) {
        body["seconds"] = Value::Number(seconds.into());
    }
    agentx_core::codec::apply_extra_body(&mut body, &provider.extra_body);
    let _ = inspect_outbound(state, cfg, &provider.id, &mut body)?;
    let payload = serde_json::to_vec(&body)
        .map_err(|err| CapError::bad_request(format!("序列化视频请求失败：{err}")))?;
    let started = std::time::Instant::now();
    let response = crate::plugin_bridge::plugin_fetch(
        state,
        &provider,
        &resolved.value,
        "POST",
        "videos",
        Some("application/json"),
        Some(payload),
    )
    .await
    .map_err(|err| CapError::bad_gateway(format!("调用视频上游失败：{err}")))?;
    if !response.status.is_success() {
        let message = agentx_core::codec::extract_upstream_error_message(&response.body);
        record_capability_usage(
            state,
            "video",
            &provider.id,
            &resolved.value,
            started,
            response.status.as_u16(),
            Some(&message),
        )
        .await;
        return Err(CapError::bad_gateway(format!(
            "上游视频生成失败 HTTP {}：{message}",
            response.status
        )));
    }
    record_capability_usage(
        state,
        "video",
        &provider.id,
        &resolved.value,
        started,
        response.status.as_u16(),
        None,
    )
    .await;
    let value: Value = serde_json::from_slice(&response.body)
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
        provider_id: provider.id.clone(),
        model: resolved.value.clone(),
        upstream_id,
        status: job_status,
        progress,
        error,
        file_name: None,
        download_url: None,
        created_at_ms: now,
        updated_at_ms: now,
        prompt: prompt.to_string(),
    };
    store_video_job(state, job).await
}

async fn find_provider_for_job<'a>(
    state: &AppState,
    cfg: &'a AppConfig,
    provider_id: &str,
) -> Result<ProviderConfig, CapError> {
    let providers = all_providers(state, cfg).await;
    providers
        .into_iter()
        .find(|provider| provider.id == provider_id)
        .ok_or_else(|| CapError::unavailable("视频任务对应的供应商已不存在"))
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
    let provider = find_provider_for_job(state, cfg, &job.provider_id).await?;
    if is_workbuddy_virtual(&provider) {
        return poll_workbuddy_video_job(state, &job, &provider).await;
    }
    if is_muse_virtual(&provider) {
        return poll_muse_video_job(state, &job, &provider).await;
    }
    let base = provider_media_base(&provider)?;
    let url = openai_media_url(base, &format!("/videos/{}", job.upstream_id));
    let headers = provider_auth_headers(state, &provider);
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

async fn poll_workbuddy_video_job(
    state: &AppState,
    job: &VideoJob,
    provider: &ProviderConfig,
) -> Result<VideoJob, CapError> {
    let payload = serde_json::to_vec(&json!({ "task_id": job.upstream_id }))
        .map_err(|err| CapError::bad_request(format!("序列化视频任务查询失败：{err}")))?;
    let response = crate::plugin_bridge::plugin_fetch(
        state,
        provider,
        &job.model,
        "POST",
        "videos/tasks",
        Some("application/json"),
        Some(payload),
    )
    .await
    .map_err(|err| CapError::bad_gateway(format!("查询视频任务失败：{err}")))?;
    if !response.status.is_success() {
        let message = workbuddy_error_message(&response.body);
        return Err(CapError::bad_gateway(format!(
            "查询视频任务失败 HTTP {}：{message}",
            response.status
        )));
    }
    let value =
        parse_workbuddy_value(&response.body, &provider.name).map_err(CapError::bad_gateway)?;
    let data = value
        .get("data")
        .filter(|data| data.is_object())
        .ok_or_else(|| CapError::bad_gateway("解析视频状态失败：缺少 data"))?;
    let raw_status = data
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("queued");
    let job_status = match raw_status.trim().to_ascii_lowercase().as_str() {
        "completed" | "succeeded" | "success" | "done" => "completed".to_string(),
        "failed" | "error" | "cancelled" | "canceled" => "failed".to_string(),
        "processing" | "running" | "in_progress" | "in-progress" => "in_progress".to_string(),
        _ => "queued".to_string(),
    };
    let error = data
        .get("error")
        .and_then(|err| {
            err.as_str().map(str::to_string).or_else(|| {
                err.get("message")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
        })
        .or_else(|| {
            data.get("message")
                .and_then(Value::as_str)
                .map(str::to_string)
                .filter(|message| !message.trim().is_empty())
        });
    let download_url = data
        .get("data")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .and_then(|item| item.get("url"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|url| !url.trim().is_empty());
    let mut updated = job.clone();
    updated.status = job_status;
    if let Some(progress) = data.get("progress").and_then(Value::as_f64) {
        updated.progress = Some(progress);
    }
    updated.error = error;
    if download_url.is_some() {
        updated.download_url = download_url;
    }
    updated.updated_at_ms = crate::now_ms();
    let _guard = state.inner.capabilities.media_lock.lock().await;
    let mut jobs = load_jobs(state);
    if let Some(slot) = jobs.iter_mut().find(|item| item.id == job.id) {
        *slot = updated.clone();
    }
    save_jobs(state, &jobs)?;
    Ok(updated)
}

async fn poll_muse_video_job(
    state: &AppState,
    job: &VideoJob,
    provider: &ProviderConfig,
) -> Result<VideoJob, CapError> {
    let response = crate::plugin_bridge::plugin_fetch(
        state,
        provider,
        &job.model,
        "GET",
        &format!("videos/{}", job.upstream_id),
        None,
        None,
    )
    .await
    .map_err(|err| CapError::bad_gateway(format!("查询视频任务失败：{err}")))?;
    if !response.status.is_success() {
        let message = agentx_core::codec::extract_upstream_error_message(&response.body);
        return Err(CapError::bad_gateway(format!(
            "查询视频任务失败 HTTP {}：{message}",
            response.status
        )));
    }
    let value: Value = serde_json::from_slice(&response.body)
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
    if let Some(slot) = jobs.iter_mut().find(|item| item.id == job.id) {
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
    let provider = find_provider_for_job(state, cfg, &job.provider_id).await?;
    if is_workbuddy_virtual(&provider) {
        return download_workbuddy_video(state, job).await;
    }
    if is_muse_virtual(&provider) {
        return download_muse_video(state, job, &provider).await;
    }
    let base = provider_media_base(&provider)?;
    let url = openai_media_url(base, &format!("/videos/{}/content", job.upstream_id));
    let headers = provider_auth_headers(state, &provider);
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

async fn download_workbuddy_video(
    state: &AppState,
    job: &VideoJob,
) -> Result<(VideoJob, String), CapError> {
    let url = job
        .download_url
        .clone()
        .filter(|url| !url.trim().is_empty())
        .ok_or_else(|| CapError::bad_gateway("WorkBuddy 视频任务没有返回下载地址"))?;
    let response = state
        .inner
        .http
        .get(&url)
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
        .to_ascii_lowercase();
    let bytes = read_limited_bytes(response, MAX_VIDEO_BYTES)
        .await
        .map_err(CapError::bad_gateway)?;
    let lower_url = url.to_ascii_lowercase();
    let ext = if content_type.contains("webm") || lower_url.contains(".webm") {
        "webm"
    } else if content_type.contains("quicktime") || lower_url.contains(".mov") {
        "mov"
    } else {
        "mp4"
    };
    let rel = save_media_bytes(state, "videos", &bytes, ext)?;
    update_job_file(state, &job.id, rel, job.clone()).await
}

async fn download_muse_video(
    state: &AppState,
    job: &VideoJob,
    provider: &ProviderConfig,
) -> Result<(VideoJob, String), CapError> {
    let response = crate::plugin_bridge::plugin_fetch(
        state,
        provider,
        &job.model,
        "GET",
        &format!("videos/{}/content", job.upstream_id),
        None,
        None,
    )
    .await
    .map_err(|err| CapError::bad_gateway(format!("下载视频失败：{err}")))?;
    if !response.status.is_success() {
        let message = agentx_core::codec::extract_upstream_error_message(&response.body);
        return Err(CapError::bad_gateway(format!(
            "下载视频失败 HTTP {}：{message}",
            response.status
        )));
    }
    if response.body.len() > MAX_VIDEO_BYTES {
        return Err(CapError::bad_gateway(format!(
            "下载视频失败：文件超过 {} MiB 限制",
            MAX_VIDEO_BYTES / (1024 * 1024)
        )));
    }
    let content_type = response.content_type.unwrap_or_default().to_ascii_lowercase();
    let ext = if content_type.contains("webm") {
        "webm"
    } else if content_type.contains("quicktime") {
        "mov"
    } else {
        "mp4"
    };
    let rel = save_media_bytes(state, "videos", &response.body, ext)?;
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
    let started = std::time::Instant::now();
    if is_workbuddy_virtual(&resolved.provider) {
        let boundary = format!("----agentx{}", uuid::Uuid::new_v4().simple());
        let body = build_multipart_body(
            &boundary,
            &fields,
            &resolved.target.upstream_model,
            &filename,
            &content_type,
            &bytes,
        );
        let content_type_header = format!("multipart/form-data; boundary={boundary}");
        let response = crate::plugin_bridge::plugin_fetch(
            &state,
            &resolved.provider,
            &resolved.target.upstream_model,
            "POST",
            "audio/transcriptions",
            Some(&content_type_header),
            Some(body),
        )
        .await
        .map_err(|err| CapError::bad_gateway(format!("请求语音转文字上游失败：{err}")))?;
        let status = response.status;
        let response_type = response
            .content_type
            .clone()
            .unwrap_or_else(|| "application/json".to_string());
        let bytes = response.body;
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
            let message = workbuddy_error_message(&bytes);
            return Err(CapError::bad_gateway(format!(
                "上游语音转文字失败 HTTP {status}：{message}"
            )));
        }
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, response_type)
            .body(Body::from(bytes))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()));
    }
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
    let mut upstream = body.clone();
    if let Some(obj) = upstream.as_object_mut() {
        obj.insert(
            "model".to_string(),
            Value::String(resolved.target.upstream_model.clone()),
        );
    }
    agentx_core::codec::apply_extra_body(&mut upstream, &resolved.provider.extra_body);
    inspect_outbound(&state, &cfg, &resolved.provider.id, &mut upstream)?;
    let started = std::time::Instant::now();
    if is_workbuddy_virtual(&resolved.provider) {
        let payload = serde_json::to_vec(&upstream)
            .map_err(|err| CapError::bad_request(format!("序列化语音合成请求失败：{err}")))?;
        let response = crate::plugin_bridge::plugin_fetch(
            &state,
            &resolved.provider,
            &resolved.target.upstream_model,
            "POST",
            "audio/speech",
            Some("application/json"),
            Some(payload),
        )
        .await
        .map_err(|err| CapError::bad_gateway(format!("请求语音合成上游失败：{err}")))?;
        let status = response.status;
        let content_type = response
            .content_type
            .clone()
            .unwrap_or_else(|| "audio/wav".to_string());
        let bytes = response.body;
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
            let message = workbuddy_error_message(&bytes);
            return Err(CapError::bad_gateway(format!(
                "上游语音合成失败 HTTP {status}：{message}"
            )));
        }
        return Ok(Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(bytes))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()));
    }
    let base = provider_media_base(&resolved.provider)?;
    let url = openai_media_url(base, "/audio/speech");
    let headers = provider_auth_headers(&state, &resolved.provider);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workbuddy_image_body_matches_magpie_shape() {
        let hunyuan = workbuddy_image_body("hy-image-3.5", "一只猫", Some("auto"), Some(2), None);
        assert_eq!(hunyuan["model"], "hy-image-3.5");
        assert_eq!(hunyuan["n"], 2);
        assert!(hunyuan.get("size").is_none());

        let gpt = workbuddy_image_body(
            "gpt-image-2.5",
            "一只猫",
            Some("1024x1024"),
            None,
            Some("b64_json"),
        );
        assert_eq!(gpt["size"], "1024x1024");
        assert_eq!(gpt["response_format"], "b64_json");
    }

    #[test]
    fn workbuddy_video_body_uses_supported_extras() {
        let body = workbuddy_video_body("kling-video-v3", "海边日落", Some("1280x720"), Some(5));
        assert_eq!(body["model"], "kling-video-v3");
        assert_eq!(body["seconds"], 5);
        assert_eq!(body["watermark"], true);
        assert_eq!(body["extra_parameters"]["resolution"], "720P");
        assert_eq!(body["extra_parameters"]["aspect_ratio"], "16:9");
        assert_eq!(body["extra_parameters"]["enable_audio"], true);

        let portrait = workbuddy_video_body("kling-video-v3", "海边日落", Some("720x1280"), None);
        assert_eq!(portrait["extra_parameters"]["aspect_ratio"], "9:16");
        assert_eq!(portrait["seconds"], 5);
    }

    #[test]
    fn workbuddy_multipart_body_keeps_file_and_fields() {
        let body = build_multipart_body(
            "----test",
            &[("response_format".into(), "json".into())],
            "workbuddy-transcribe",
            "clip.wav",
            "audio/wav",
            b"RIFF1234",
        );
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("name=\"model\""));
        assert!(text.contains("workbuddy-transcribe"));
        assert!(text.contains("name=\"file\"; filename=\"clip.wav\""));
        assert!(text.contains("Content-Type: audio/wav"));
        assert!(text.contains("RIFF1234"));
        assert!(text.ends_with("------test--\r\n"));
    }

    #[test]
    fn workbuddy_envelope_errors_are_surfaced() {
        let ok = parse_workbuddy_value(br#"{"code":0,"msg":"ok","data":{"id":"t1"}}"#, "WorkBuddy")
            .expect("code 0 succeeds");
        assert_eq!(ok["data"]["id"], "t1");
        let err = parse_workbuddy_value(br#"{"code":"11133","msg":"bad model"}"#, "WorkBuddy")
            .unwrap_err();
        assert!(err.contains("bad model"));
        assert!(err.contains("11133"));
    }
}
