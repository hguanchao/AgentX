//! Vision model selection, image description cache, proxy fallback and the
//! `analyze_image` MCP tool.

use std::time::{Duration, UNIX_EPOCH};

use agentx_config::AppConfig;
use agentx_core::ir::{ContentBlock, ImageBlock, ImageSource, Request};
use base64::Engine as _;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{all_providers, capability_chain, model_supports_image, vision_cache_dir, CapError};
use crate::AppState;

const DEFAULT_VISION_PROMPT: &str =
    "请用中文客观、完整地描述这张图片，包括可见文字、界面元素、对象和关键细节。";
const MAX_LOCAL_IMAGE_BYTES: usize = 20 * 1024 * 1024;

pub(crate) fn request_needs_fallback(
    cfg: &AppConfig,
    provider: &agentx_config::ProviderConfig,
    model: &str,
    req: &Request,
) -> bool {
    if cfg.capabilities.vision == agentx_config::CapabilityTarget::Off {
        return false;
    }
    let has_image = req.messages.iter().any(|message| {
        message
            .blocks
            .iter()
            .any(|block| matches!(block, ContentBlock::Image(_)))
    });
    if !has_image {
        return false;
    }
    model_supports_image(provider, model) == Some(false)
}

pub(crate) async fn replace_images(
    state: &AppState,
    cfg: &AppConfig,
    req: &mut Request,
) -> Result<(), CapError> {
    let providers = all_providers(state, cfg).await;
    for message in &mut req.messages {
        for block in &mut message.blocks {
            let ContentBlock::Image(image) = block else {
                continue;
            };
            let description = describe_image(state, cfg, &providers, image, None).await?;
            *block = ContentBlock::Text(format!("[图片内容]\n{description}"));
        }
    }
    Ok(())
}

pub(crate) async fn describe_image(
    state: &AppState,
    cfg: &AppConfig,
    providers: &[agentx_config::ProviderConfig],
    image: &ImageBlock,
    prompt: Option<&str>,
) -> Result<String, CapError> {
    let extra = prompt.map(str::trim).filter(|value| !value.is_empty());
    let prompt = match extra {
        Some(extra) => format!("{DEFAULT_VISION_PROMPT}\n补充要求：{extra}"),
        None => DEFAULT_VISION_PROMPT.to_string(),
    };
    let image_url = image.url_string();
    let cache_key = {
        let mut hasher = Sha256::new();
        hasher.update(image_url.as_bytes());
        hasher.update(b"\0");
        hasher.update(prompt.as_bytes());
        format!("{:x}", hasher.finalize())
    };
    if let Some(hit) = read_cache(state, &cache_key) {
        return Ok(hit);
    }

    let chain = capability_chain(providers, &cfg.capabilities.vision, "vision");
    if chain.is_empty() {
        return Err(CapError::forbidden(
            "识图模型已关闭或没有可用模型，请在设置 › 模型能力中选择识图模型",
        ));
    }
    let (bind, port) = gateway_address(state, cfg).await?;
    let gateway_key = cfg.gateway.api_key.clone().unwrap_or_default();
    let http = &state.inner.http;
    let mut last_error = String::new();
    for candidate in chain {
        let url = format!("http://{bind}:{port}/v1/chat/completions");
        let body = json!({
            "model": candidate,
            "stream": false,
            "messages": [{
                "role": "user",
                "content": [
                    { "type": "text", "text": prompt },
                    { "type": "image_url", "image_url": { "url": image_url } }
                ]
            }]
        });
        let response = http
            .post(&url)
            .header("Authorization", format!("Bearer {gateway_key}"))
            .header("Content-Type", "application/json")
            .timeout(Duration::from_secs(180))
            .json(&body)
            .send()
            .await;
        let response = match response {
            Ok(response) => response,
            Err(err) => {
                last_error = format!("{candidate}: {err}");
                continue;
            }
        };
        let status = response.status();
        let bytes = response.bytes().await.unwrap_or_default();
        if !status.is_success() {
            let message = agentx_core::codec::extract_upstream_error_message(&bytes);
            last_error = format!("{candidate}: HTTP {status} {message}");
            continue;
        }
        let value: Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(err) => {
                last_error = format!("{candidate}: 解析识图响应失败：{err}");
                continue;
            }
        };
        let text = extract_chat_text(&value);
        if text.trim().is_empty() {
            last_error = format!("{candidate}: 识图模型返回了空内容");
            continue;
        }
        let text = text.trim().to_string();
        write_cache(state, &cache_key, &text);
        return Ok(text);
    }
    Err(CapError::bad_gateway(format!("识图失败：{last_error}")))
}

fn gateway_http_host(bind: &str) -> String {
    let host = bind.trim();
    let host = if host.is_empty() || host == "0.0.0.0" || host == "::" {
        "127.0.0.1"
    } else {
        host
    };
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

async fn gateway_address(state: &AppState, cfg: &AppConfig) -> Result<(String, u16), CapError> {
    if let Some(runtime) = state.runtime_snapshot().await {
        if runtime.port != 0 {
            return Ok((gateway_http_host(&runtime.bind), runtime.port));
        }
    }
    if cfg.gateway.port == 0 {
        return Err(CapError::unavailable("本地网关尚未启动，无法调用识图模型"));
    }
    Ok((gateway_http_host(&cfg.gateway.bind), cfg.gateway.port))
}

fn extract_chat_text(value: &Value) -> String {
    let content = value
        .pointer("/choices/0/message/content")
        .cloned()
        .unwrap_or(Value::Null);
    match content {
        Value::String(text) => text,
        Value::Array(parts) => parts
            .into_iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str).map(str::to_string))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn cache_path(state: &AppState, key: &str) -> std::path::PathBuf {
    vision_cache_dir(state).join(format!("{key}.json"))
}

fn read_cache(state: &AppState, key: &str) -> Option<String> {
    let raw = std::fs::read_to_string(cache_path(state, key)).ok()?;
    let value: Value = serde_json::from_str(&raw).ok()?;
    value
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|text| !text.trim().is_empty())
}

fn write_cache(state: &AppState, key: &str, description: &str) {
    let dir = vision_cache_dir(state);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join(format!("{key}.json"));
    let body = json!({ "description": description, "createdAtMs": crate::now_ms() });
    let tmp = dir.join(format!("{key}.tmp"));
    if std::fs::write(&tmp, body.to_string()).is_err() {
        return;
    }
    let _ = std::fs::rename(&tmp, &path);
    prune_cache(&dir);
}

fn prune_cache(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(u64, std::path::PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                return None;
            }
            let modified = entry
                .metadata()
                .ok()?
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_millis() as u64;
            Some((modified, path))
        })
        .collect();
    if files.len() <= 600 {
        return;
    }
    files.sort_by_key(|(modified, _)| *modified);
    for (_, path) in files.into_iter().take(100) {
        let _ = std::fs::remove_file(path);
    }
}

/// MCP `analyze_image`: accepts a local path, URL or data URL.
pub(crate) async fn analyze_image_tool(
    state: &AppState,
    cfg: &AppConfig,
    args: &Value,
) -> Result<String, CapError> {
    let image_ref = args
        .get("image")
        .or_else(|| args.get("path"))
        .or_else(|| args.get("url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            CapError::bad_request("analyze_image 需要提供 image（本地路径、URL 或 data URL）")
        })?;
    let image = image_block_from_reference(image_ref)?;
    let prompt = args.get("prompt").and_then(Value::as_str);
    let providers = all_providers(state, cfg).await;
    describe_image(state, cfg, &providers, &image, prompt).await
}

fn image_block_from_reference(raw: &str) -> Result<ImageBlock, CapError> {
    if raw.starts_with("data:image/") {
        return ImageBlock::from_data_uri(raw, None)
            .ok_or_else(|| CapError::bad_request("data URL 不是有效的 base64 图片"));
    }
    if raw.starts_with("http://") || raw.starts_with("https://") {
        return Ok(ImageBlock {
            source: ImageSource::Url {
                url: raw.to_string(),
                media_type: None,
            },
            detail: None,
            cache_control: None,
        });
    }
    let path = std::path::Path::new(raw);
    let metadata = std::fs::metadata(path)
        .map_err(|err| CapError::bad_request(format!("读取图片失败：{err}")))?;
    if !metadata.is_file() {
        return Err(CapError::bad_request("图片路径不是文件"));
    }
    if metadata.len() as usize > MAX_LOCAL_IMAGE_BYTES {
        return Err(CapError::bad_request("图片文件超过 20MB 限制"));
    }
    let bytes =
        std::fs::read(path).map_err(|err| CapError::bad_request(format!("读取图片失败：{err}")))?;
    let media_type = match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => "image/jpeg",
    };
    Ok(ImageBlock {
        source: ImageSource::Base64 {
            media_type: media_type.to_string(),
            data: base64::engine::general_purpose::STANDARD.encode(bytes),
        },
        detail: None,
        cache_control: None,
    })
}

#[cfg(test)]
mod tests {
    use super::gateway_http_host;

    #[test]
    fn gateway_host_brackets_ipv6_and_maps_wildcards() {
        assert_eq!(gateway_http_host("127.0.0.1"), "127.0.0.1");
        assert_eq!(gateway_http_host("0.0.0.0"), "127.0.0.1");
        assert_eq!(gateway_http_host("::"), "127.0.0.1");
        assert_eq!(gateway_http_host("::1"), "[::1]");
        assert_eq!(gateway_http_host("[::1]"), "[::1]");
    }
}
