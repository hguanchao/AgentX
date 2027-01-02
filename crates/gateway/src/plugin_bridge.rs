//! Local bridge that turns plugin providers into ordinary AgentX providers.
//!
//! [`virtual_providers`] builds one virtual [`ProviderConfig`] per plugin
//! provider and AgentX protocol (Anthropic / Responses / Chat). Their
//! `base_url` points at `/__plugin_bridge/{token}/{provider}/{protocol}/v1`
//! on the local gateway; requests AgentX generates normally are forwarded by
//! [`handle_bridge`] through the provider plugin host's streaming `fetch`.

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use agentx_config::{AppConfig, ModelSettings, ProviderConfig, MODEL_REASONING_EFFORTS};
use agentx_core::Protocol;
use agentx_plugins::provider::{
    model_protocol, npm_base, HostMessage, PluginProtocol, ProviderCatalog,
    ProviderHost, ProviderModelSettings, ProviderModelView, ProviderView,
};
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine as _;
use futures_util::Stream;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::AppState;

const BRIDGE_PREFIX: &str = "/__plugin_bridge";
/// Provider host charges each chunk frame its bytes plus FRAME_OVERHEAD (2048)
/// against the fetch credit window; readers must credit the full frame cost.
const HOST_FRAME_OVERHEAD: u64 = 2048;

fn host_chunk_credit(bytes: usize) -> u64 {
    bytes as u64 + HOST_FRAME_OVERHEAD
}

pub(crate) fn agentx_protocol(proto: PluginProtocol) -> Protocol {
    match proto {
        PluginProtocol::Anthropic => Protocol::Anthropic,
        PluginProtocol::Responses => Protocol::Responses,
        PluginProtocol::Chat => Protocol::OpenAi,
    }
}

fn protocol_label(proto: PluginProtocol) -> &'static str {
    match proto {
        PluginProtocol::Anthropic => "Anthropic",
        PluginProtocol::Responses => "Responses",
        PluginProtocol::Chat => "Chat",
    }
}

fn protocol_from_segment(segment: &str) -> Option<PluginProtocol> {
    match segment {
        "anthropic" => Some(PluginProtocol::Anthropic),
        "responses" => Some(PluginProtocol::Responses),
        "chat" => Some(PluginProtocol::Chat),
        _ => None,
    }
}

fn loopback_host(bind: &str) -> String {
    let bind = bind.trim();
    if bind.is_empty() || bind == "0.0.0.0" || bind == "::" {
        return "127.0.0.1".to_string();
    }
    if bind.contains(':') && !bind.starts_with('[') {
        return format!("[{bind}]");
    }
    bind.to_string()
}

fn declared_model_protocol(model: &ProviderModelView) -> Option<PluginProtocol> {
    match model.protocol.as_str() {
        "anthropic" => Some(PluginProtocol::Anthropic),
        "responses" => Some(PluginProtocol::Responses),
        "chat" => Some(PluginProtocol::Chat),
        _ => model_protocol(model),
    }
}

/// The protocol a plugin model is actually served on: a saved per-model
/// override wins, otherwise the protocol derived from the model's npm.
pub(crate) fn effective_model_protocol(
    provider: &ProviderView,
    model: &ProviderModelView,
) -> Option<PluginProtocol> {
    if let Some(protocol) = provider
        .model_settings
        .get(&model.id)
        .and_then(|settings| settings.protocol)
    {
        return Some(protocol);
    }
    declared_model_protocol(model)
}

/// The model whose package and URL a request on `proto` should use: the model
/// itself when its declared protocol matches, otherwise the plugin's first
/// model of that protocol (mirrors Magpie's routedModel).
fn route_model_for<'a>(
    provider: &'a ProviderView,
    model: &'a ProviderModelView,
    proto: PluginProtocol,
) -> &'a ProviderModelView {
    if declared_model_protocol(model) == Some(proto) {
        return model;
    }
    provider
        .models
        .iter()
        .find(|item| declared_model_protocol(item) == Some(proto))
        .unwrap_or(model)
}

/// Groups a plugin provider's models by the AgentX protocol they are served
/// on, primary protocol first, keeping the host's model order in each group.
fn provider_groups(provider: &ProviderView) -> Vec<(PluginProtocol, Vec<&ProviderModelView>)> {
    let primary = model_protocol(&ProviderModelView {
        npm: provider.npm.clone(),
        ..Default::default()
    })
    .unwrap_or(PluginProtocol::Chat);
    let mut order = vec![
        PluginProtocol::Anthropic,
        PluginProtocol::Responses,
        PluginProtocol::Chat,
    ];
    order.sort_by_key(|proto| u8::from(*proto != primary));
    let mut groups = Vec::new();
    for proto in order {
        let models: Vec<&ProviderModelView> = provider
            .models
            .iter()
            .filter(|model| effective_model_protocol(provider, model) == Some(proto))
            .collect();
        if !models.is_empty() {
            groups.push((proto, models));
        }
    }
    groups
}

fn virtual_provider_id(provider_id: &str, proto: PluginProtocol) -> String {
    format!("plugin-{provider_id}-{}", proto.as_str())
}

/// Muse models exposed by the Muse adapter: image / video models only
/// advertise their media capability so they are not mistaken for chat models.
fn muse_media_capability(model_id: &str) -> Option<&'static str> {
    let id = model_id.trim().to_ascii_lowercase();
    let short = id.rsplit('/').next().unwrap_or(&id);
    if short.starts_with("muse-video") {
        Some("video_generation")
    } else if short.starts_with("muse-image") {
        Some("image_generation")
    } else {
        None
    }
}

fn workbuddy_media_capability(provider_id: &str, model_id: &str) -> Option<&'static str> {
    if !matches!(provider_id, "workbuddy" | "workbuddy-ai") {
        return None;
    }
    let id = model_id.trim().to_ascii_lowercase();
    let short = id.rsplit('/').next().unwrap_or(&id);
    const VIDEO: [&str; 10] = [
        "video", "kling", "sora", "veo", "seedance", "hailuo", "runway", "pika", "cogvideo", "vidu",
    ];
    const IMAGE: [&str; 17] = [
        "image",
        "imagen",
        "imagine",
        "dall-e",
        "dalle",
        "flux",
        "seedream",
        "cogview",
        "stable-diffusion",
        "sdxl",
        "wanx",
        "kolors",
        "hidream",
        "banana",
        "sensenova-u1",
        "midjourney",
        "h3-image",
    ];
    if short.contains("transcribe")
        || short.contains("whisper")
        || short.contains("asr")
        || short.contains("speech-to-text")
    {
        return Some("speech_to_text");
    }
    if short.contains("tts")
        || short.contains("text-to-speech")
        || short.contains("speech")
        || short.contains("voice")
        || short.contains("cosyvoice")
    {
        return Some("text_to_speech");
    }
    if VIDEO.iter().any(|marker| short.contains(marker)) {
        return Some("video_generation");
    }
    if IMAGE.iter().any(|marker| short.contains(marker)) {
        return Some("image_generation");
    }
    None
}

/// Builds the model metadata a plugin provider's model exposes to agents and
/// routing: the plugin catalog's context/output/input/reasoning fields answer
/// when the user has not saved their own override for that model.
fn plugin_model_settings(
    provider_id: &str,
    model: &ProviderModelView,
    override_settings: Option<&ProviderModelSettings>,
) -> ModelSettings {
    let input_types = if !model.inputs.is_empty() {
        model.inputs.clone()
    } else if model.image {
        vec!["text".to_string(), "image".to_string()]
    } else {
        vec!["text".to_string()]
    };
    let capabilities = if let Some(media) = workbuddy_media_capability(provider_id, &model.id)
        .or_else(|| (provider_id == "muse").then(|| muse_media_capability(&model.id)).flatten())
    {
        vec![media.to_string()]
    } else if model.reasoning {
        vec!["tools".to_string(), "reasoning".to_string()]
    } else {
        vec!["tools".to_string()]
    };
    let mut reasoning_efforts: Vec<String> = Vec::new();
    if model.reasoning {
        for raw in &model.variants {
            let value = if raw.eq_ignore_ascii_case("none") {
                "off".to_string()
            } else {
                raw.trim().to_ascii_lowercase()
            };
            if MODEL_REASONING_EFFORTS.contains(&value.as_str())
                && !reasoning_efforts.contains(&value)
            {
                reasoning_efforts.push(value);
            }
        }
    }
    let mut settings = ModelSettings {
        context_window: (model.context > 0).then_some(model.context),
        max_output: (model.output > 0).then_some(model.output),
        input_types,
        capabilities,
        reasoning_efforts,
        ..Default::default()
    };
    if let Some(over) = override_settings {
        if over.context_window.is_some() {
            settings.context_window = over.context_window;
        }
        if over.max_output.is_some() {
            settings.max_output = over.max_output;
        }
        if over.price_input.is_some() {
            settings.price_input = over.price_input;
        }
        if over.price_output.is_some() {
            settings.price_output = over.price_output;
        }
        if !over.input_types.is_empty() {
            settings.input_types = over.input_types.clone();
        }
        if !over.capabilities.is_empty() {
            settings.capabilities = over.capabilities.clone();
        }
        if !over.reasoning_efforts.is_empty() {
            settings.reasoning_efforts = over.reasoning_efforts.clone();
        }
        if let Some(client_identity) = over.client_identity {
            settings.client_identity = Some(client_identity);
        }
    }
    settings
}

/// Virtual providers for every provider plugin currently loaded, ready to be
/// appended to `AppConfig::providers` for routing and model listing. Reuses
/// the caller's config snapshot and borrows the plugin catalog without cloning.
/// Loopback bridge root (`http://host:port/__plugin_bridge/{token}`); `None` when the gateway is not listening.
pub(crate) async fn bridge_root(state: &AppState, cfg: &AppConfig) -> Option<String> {
    let runtime = state.runtime_snapshot().await;
    let (bind, port) = match runtime {
        Some(runtime) => (runtime.bind, runtime.port),
        None => (cfg.gateway.bind.clone(), cfg.gateway.port),
    };
    if port == 0 {
        return None;
    }
    let host = loopback_host(&bind);
    Some(format!(
        "http://{host}:{port}{BRIDGE_PREFIX}/{}",
        state.inner.bridge_token
    ))
}

pub(crate) async fn virtual_providers_with_config(
    state: &AppState,
    cfg: &AppConfig,
) -> Vec<ProviderConfig> {
    let Some(root) = bridge_root(state, cfg).await else {
        return Vec::new();
    };
    state
        .inner
        .plugins
        .providers()
        .with_catalog(|catalog| build_virtual_providers(catalog, &root))
}

fn build_virtual_providers(catalog: &ProviderCatalog, root: &str) -> Vec<ProviderConfig> {
    if catalog.state != "ready" || catalog.providers.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    for provider in &catalog.providers {
        let account_keys: Vec<String> = provider
            .accounts
            .iter()
            .map(|account| account.key.clone())
            .filter(|key| !key.trim().is_empty())
            .collect();
        // 未登录账号前不生成虚拟 Provider：模型不进入 /v1/models、Agent 可选列表与路由。
        // 停用的订阅供应商同样不参与路由和模型目录。
        if !provider.enabled || !provider.signed_in || account_keys.is_empty() {
            continue;
        }
        let groups = provider_groups(provider);
        let multi = groups.len() > 1;
        for (proto, models) in groups {
            let mut model_names = Vec::new();
            let mut available_models = Vec::new();
            let mut model_map = std::collections::HashMap::new();
            let mut model_settings = std::collections::HashMap::new();
            for model in models {
                let agentx_name = format!("{}/{}", provider.id, model.id);
                let upstream = if model.api_id.trim().is_empty() {
                    model.id.clone()
                } else {
                    model.api_id.clone()
                };
                let settings = plugin_model_settings(
                    &provider.id,
                    model,
                    provider.model_settings.get(&model.id),
                );
                if model.selected {
                    if !model_names.contains(&agentx_name) {
                        model_names.push(agentx_name.clone());
                    }
                } else {
                    // WorkBuddy 与 Muse 的媒体接口可直接调用未勾选用于聊天的目录模型：
                    // 仅将未勾选的媒体模型放入 available_models，仍不进入聊天模型列表。
                    let is_media_plugin = matches!(provider.id.as_str(), "workbuddy" | "workbuddy-ai" | "muse");
                    let media_capable = settings
                        .capabilities
                        .iter()
                        .any(|cap| crate::capabilities::MEDIA_CAPABILITIES.contains(&cap.as_str()));
                    if !is_media_plugin || !media_capable {
                        continue;
                    }
                    if !available_models.contains(&agentx_name) {
                        available_models.push(agentx_name.clone());
                    }
                }
                if model.selected {
                    if let Some(overrides) = provider.model_settings.get(&model.id) {
                        for alias in &overrides.aliases {
                            let alias = alias.trim();
                            if alias.is_empty() {
                                continue;
                            }
                            let alias_name = format!("{}/{}", provider.id, alias);
                            if alias_name == agentx_name || model_map.contains_key(&alias_name) {
                                continue;
                            }
                            model_map.insert(alias_name.clone(), upstream.clone());
                            model_settings.insert(alias_name, settings.clone());
                        }
                    }
                }
                model_map.insert(agentx_name.clone(), upstream);
                model_settings.insert(agentx_name, settings);
            }
            if model_names.is_empty() && available_models.is_empty() {
                continue;
            }
            let name = if multi {
                format!("{} · {}", provider.name, protocol_label(proto))
            } else {
                provider.name.clone()
            };
            out.push(ProviderConfig {
                id: virtual_provider_id(&provider.id, proto),
                name,
                protocol: agentx_protocol(proto),
                base_url: format!("{root}/{}/{}/v1", provider.id, proto.as_str()),
                base_urls: std::collections::HashMap::new(),
                auth_mode: agentx_config::AuthMode::ApiKey,
                subscription_kind: None,
                api_keys: account_keys.clone(),
                accounts: Vec::new(),
                models: model_names,
                available_models,
                model_map,
                model_settings,
                enabled: true,
                accent: "#6E73F7".to_string(),
                headers: provider.headers.clone(),
                extra_body: provider.extra_body.clone(),
                client_identity: provider.client_identity,
            });
        }
    }
    out
}

/// The Magpie `pluginRequestBase` rule: loader base, else the model's URL,
/// the provider's API, the AI SDK package's default, with an Anthropic model
/// whose own URL ends in `/v1` kept under the loader's `/v1`.
fn plugin_request_base(
    loader: &str,
    model_url: &str,
    provider_api: &str,
    npm: &str,
    proto: PluginProtocol,
) -> String {
    let first = [loader, model_url, provider_api, npm_base(npm).unwrap_or("")]
        .into_iter()
        .find(|part| !part.trim().is_empty())
        .unwrap_or("");
    let mut base = first.trim().trim_end_matches('/').to_string();
    if base.is_empty() || loader.trim().is_empty() || proto != PluginProtocol::Anthropic {
        return base;
    }
    if model_url.trim().trim_end_matches('/').ends_with("/v1") && !base.ends_with("/v1") {
        base.push_str("/v1");
    }
    base
}

fn account_from_headers(headers: &HeaderMap) -> String {
    if let Some(key) = headers
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return key.to_string();
    }
    if let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
    {
        if let Some(rest) = value
            .strip_prefix("Bearer ")
            .or_else(|| value.strip_prefix("bearer "))
        {
            return rest.trim().to_string();
        }
        if !value.is_empty() {
            return value.to_string();
        }
    }
    String::new()
}

fn bridge_error(status: StatusCode, message: impl AsRef<str>) -> Response {
    (
        status,
        Json(json!({
            "error": {
                "message": message.as_ref(),
                "type": "plugin_bridge_error",
            }
        })),
    )
        .into_response()
}

/// Parses the plugin provider id and protocol from a virtual provider id such
/// as `plugin-workbuddy-ai-chat`.
pub(crate) fn virtual_plugin_parts(provider_id: &str) -> Option<(String, PluginProtocol)> {
    let rest = provider_id.strip_prefix("plugin-")?;
    for (suffix, proto) in [
        ("-anthropic", PluginProtocol::Anthropic),
        ("-responses", PluginProtocol::Responses),
        ("-chat", PluginProtocol::Chat),
    ] {
        if let Some(id) = rest.strip_suffix(suffix) {
            if !id.is_empty() {
                return Some((id.to_string(), proto));
            }
        }
    }
    None
}

/// WorkBuddy's plugin host natively signs chat, speech, image and video
/// requests, so its virtual providers are allowed in media capabilities.
pub(crate) fn is_workbuddy_virtual(provider: &ProviderConfig) -> bool {
    virtual_plugin_parts(&provider.id)
        .is_some_and(|(id, _)| matches!(id.as_str(), "workbuddy" | "workbuddy-ai"))
}

/// Muse 插件供应商：对话、生图与生视频都经内置引擎转发。
pub(crate) fn is_muse_virtual(provider: &ProviderConfig) -> bool {
    virtual_plugin_parts(&provider.id).is_some_and(|(id, _)| id == "muse")
}

/// 允许调用插件新媒体接口的订阅供应商（目前为 WorkBuddy 与 Muse）。
pub(crate) fn is_plugin_media_virtual(provider: &ProviderConfig) -> bool {
    is_workbuddy_virtual(provider) || is_muse_virtual(provider)
}

pub(crate) struct PluginFetchResponse {
    pub status: StatusCode,
    pub content_type: Option<String>,
    pub body: Bytes,
}

/// Sends an arbitrary signed request through the plugin host for a virtual
/// provider. Unlike the HTTP bridge this supports non-JSON bodies such as
/// multipart audio uploads and backend-side polling requests.
pub(crate) async fn plugin_fetch(
    state: &AppState,
    provider: &ProviderConfig,
    model_ref: &str,
    method: &str,
    tail: &str,
    content_type: Option<&str>,
    body: Option<Vec<u8>>,
) -> Result<PluginFetchResponse, String> {
    let Some((plugin_id, proto)) = virtual_plugin_parts(&provider.id) else {
        return Err("不是插件虚拟供应商".into());
    };
    let manager = state.inner.plugins.providers();
    let view = manager
        .provider(&plugin_id)
        .ok_or_else(|| format!("未找到插件供应商：{plugin_id}"))?;
    let stripped = model_ref
        .strip_prefix(&format!("{}/", provider.id))
        .unwrap_or(model_ref);
    let model_name = provider
        .model_map
        .get(model_ref)
        .or_else(|| provider.model_map.get(stripped))
        .cloned()
        .unwrap_or_else(|| {
            stripped
                .strip_prefix(&format!("{plugin_id}/"))
                .unwrap_or(stripped)
                .to_string()
        });
    let model = view
        .models
        .iter()
        .find(|item| {
            item.api_id == model_name
                || item.id == model_name
                || item.api_id == model_ref
                || item.id == model_ref
        })
        .cloned()
        .unwrap_or_else(|| ProviderModelView {
            id: model_name.clone(),
            name: model_name.clone(),
            npm: view.npm.clone(),
            api_id: model_name.clone(),
            ..Default::default()
        });
    let keys: Vec<&String> = provider
        .api_keys
        .iter()
        .filter(|key| !key.trim().is_empty())
        .collect();
    if keys.is_empty() {
        return Err(format!("{} 没有可用账号", view.name));
    }
    let start = state.next_key_start(&provider.id, keys.len());
    let account = keys[start % keys.len()].trim().to_string();
    let host = manager
        .host()
        .await
        .map_err(|err| format!("插件宿主不可用：{err}"))?;
    let loaded = manager
        .load_account(&plugin_id, &account)
        .await
        .map_err(|err| format!("读取 {} 的账号配置失败：{err}", view.name))?;
    let loader_base = loaded
        .get("baseURL")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let model_npm = if model.npm.trim().is_empty() {
        view.npm.as_str()
    } else {
        model.npm.as_str()
    };
    let base = plugin_request_base(loader_base, &model.url, &view.api, model_npm, proto);
    if base.is_empty() {
        return Err(format!("{} 的插件未提供接口地址", view.name));
    }
    let url = format!(
        "{}/{}",
        base.trim_end_matches('/'),
        tail.trim_start_matches('/')
    );
    let mut outbound_headers: Vec<(String, String)> = Vec::new();
    if let Some(content_type) = content_type {
        outbound_headers.push(("content-type".into(), content_type.to_string()));
    }
    outbound_headers.push(("accept".into(), "*/*".into()));
    for (name, value) in &provider.headers {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        outbound_headers.retain(|(existing, _)| !existing.eq_ignore_ascii_case(trimmed));
        outbound_headers.push((trimmed.to_ascii_lowercase(), value.trim().to_string()));
    }
    crate::client_identity::apply_client_identity(
        &mut outbound_headers,
        &provider.headers,
        provider.client_identity,
        None,
    );
    let headers: serde_json::Map<String, Value> = outbound_headers
        .into_iter()
        .map(|(name, value)| (name, Value::String(value)))
        .collect();
    let api_id = if model.api_id.trim().is_empty() {
        model.id.clone()
    } else {
        model.api_id.clone()
    };
    let params = json!({
        "provider": plugin_id,
        "account": account,
        "model": api_id,
        "npm": model_npm,
        "url": url,
        "method": method,
        "headers": Value::Object(headers),
        "body": body
            .as_ref()
            .map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes)),
    });
    let (stream_id, mut rx) = host
        .fetch(params)
        .await
        .map_err(|err| format!("调用 {} 的插件失败：{err}", view.name))?;
    let mut status = None;
    let mut response_type = None;
    let mut out = Vec::new();
    loop {
        match rx.recv().await {
            Some(HostMessage::Head {
                status: code,
                headers,
            }) => {
                status = Some(code);
                response_type = headers
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case("content-type"))
                    .map(|(_, value)| value.clone());
            }
            Some(HostMessage::Chunk(chunk)) => {
                out.extend_from_slice(&chunk);
                // Without returning credit the host pauses after its 512 KiB
                // window, hanging large media responses (e.g. base64 images).
                host.credit(stream_id, host_chunk_credit(chunk.len())).await;
            }
            Some(HostMessage::Done) | None => break,
            Some(HostMessage::Error(message)) => {
                return Err(format!("{} 请求失败：{message}", view.name))
            }
        }
    }
    let status = StatusCode::from_u16(status.unwrap_or(502)).unwrap_or(StatusCode::BAD_GATEWAY);
    Ok(PluginFetchResponse {
        status,
        content_type: response_type,
        body: Bytes::from(out),
    })
}

/// Entry for `POST /__plugin_bridge/{*rest}`.
pub(crate) async fn handle_bridge(
    State(state): State<AppState>,
    Path(rest): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    match forward(state, rest, headers, body).await {
        Ok(response) => response,
        Err((status, message)) => bridge_error(status, &message),
    }
}

async fn forward(
    state: AppState,
    rest: String,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, (StatusCode, String)> {
    let Some((prefix, tail)) = rest.split_once("/v1/") else {
        return Err((StatusCode::BAD_REQUEST, "无效的插件桥接地址".into()));
    };
    let segments: Vec<&str> = prefix.split('/').collect();
    if segments.len() != 3 || segments[0] != state.inner.bridge_token {
        return Err((StatusCode::NOT_FOUND, "插件桥接地址不存在".into()));
    }
    let (provider_id, proto_segment) = (segments[1], segments[2]);
    let proto = protocol_from_segment(proto_segment)
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "无效的插件供应商协议".into()))?;
    let manager = state.inner.plugins.providers();
    let provider = manager.provider(provider_id).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            format!("未找到插件供应商：{provider_id}"),
        )
    })?;

    let payload: Value = serde_json::from_slice(&body)
        .map_err(|err| (StatusCode::BAD_REQUEST, format!("解析请求体失败：{err}")))?;
    let model_name = payload
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                "`model` must not be empty".to_string(),
            )
        })?;
    let model = provider
        .models
        .iter()
        .find(|model| {
            (model.api_id == model_name || model.id == model_name)
                && effective_model_protocol(&provider, model) == Some(proto)
        })
        .or_else(|| {
            provider
                .models
                .iter()
                .find(|model| model.api_id == model_name || model.id == model_name)
        })
        .cloned()
        .unwrap_or_else(|| ProviderModelView {
            id: model_name.clone(),
            name: model_name.clone(),
            npm: provider.npm.clone(),
            api_id: model_name.clone(),
            ..Default::default()
        });
    // 模型被固定到目录中其它协议时，沿用该协议第一个模型的包与地址，
    // 与 Magpie 的 routedModel 一致；请求体里的模型 id 仍是原模型。
    let route_model = route_model_for(&provider, &model, proto);
    let account = account_from_headers(&headers);
    let host = manager
        .host()
        .await
        .map_err(|err| (StatusCode::BAD_GATEWAY, err))?;
    let loaded = manager
        .load_account(provider_id, &account)
        .await
        .map_err(|err| {
            (
                StatusCode::BAD_GATEWAY,
                format!("读取 {} 的账号配置失败：{err}", provider.name),
            )
        })?;
    let loader_base = loaded
        .get("baseURL")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let model_npm = if route_model.npm.trim().is_empty() {
        provider.npm.as_str()
    } else {
        route_model.npm.as_str()
    };
    let base = plugin_request_base(loader_base, &route_model.url, &provider.api, model_npm, proto);
    if base.is_empty() {
        return Err((
            StatusCode::BAD_GATEWAY,
            format!("{} 的插件未提供接口地址", provider.name),
        ));
    }
    let url = format!("{}/{}", base.trim_end_matches('/'), tail);

    let mut forwarded = serde_json::Map::new();
    for (name, value) in headers.iter() {
        let lower = name.as_str().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "authorization"
                | "x-api-key"
                | "x-goog-api-key"
                | "host"
                | "content-length"
                | "connection"
                | "transfer-encoding"
                | "accept-encoding"
                | "proxy-authorization"
                | "keep-alive"
                | "upgrade"
                | "te"
                | "trailer"
        ) {
            continue;
        }
        if let Ok(text) = value.to_str() {
            forwarded.insert(lower, Value::String(text.to_string()));
        }
    }
    if proto == PluginProtocol::Anthropic && !forwarded.contains_key("anthropic-version") {
        forwarded.insert("anthropic-version".into(), json!("2023-06-01"));
    }
    if !forwarded.contains_key("content-type") {
        forwarded.insert("content-type".into(), json!("application/json"));
    }
    let api_id = if model.api_id.trim().is_empty() {
        model.id.clone()
    } else {
        model.api_id.clone()
    };
    let params = json!({
        "provider": provider_id,
        "account": account,
        "model": api_id,
        "npm": model_npm,
        "url": url,
        "method": "POST",
        "headers": Value::Object(forwarded),
        "body": base64::engine::general_purpose::STANDARD.encode(&body),
    });
    let (stream_id, mut rx) = host.fetch(params).await.map_err(|err| {
        (
            StatusCode::BAD_GATEWAY,
            format!("调用 {} 的插件失败：{err}", provider.name),
        )
    })?;
    let first = tokio::time::timeout(Duration::from_secs(180), rx.recv())
        .await
        .map_err(|_| {
            let host = host.clone();
            tokio::spawn(async move { host.abort(stream_id).await });
            (
                StatusCode::GATEWAY_TIMEOUT,
                format!("等待 {} 响应超时", provider.name),
            )
        })?;
    match first {
        Some(HostMessage::Head {
            status,
            headers: response_headers,
        }) => {
            if let Some(said) = sign_in_header(&response_headers) {
                manager.record_sign_in(provider_id, &account, said, "request", "");
            }
            build_stream_response(host, stream_id, rx, status, response_headers)
        }
        Some(HostMessage::Error(message)) => Err((
            StatusCode::BAD_GATEWAY,
            format!("{} 请求失败：{message}", provider.name),
        )),
        Some(HostMessage::Chunk(_)) => Err((
            StatusCode::BAD_GATEWAY,
            format!("{} 的插件返回了不完整的响应", provider.name),
        )),
        Some(HostMessage::Done) | None => Err((
            StatusCode::BAD_GATEWAY,
            format!("{} 的插件未返回响应内容", provider.name),
        )),
    }
}

fn sign_in_header(headers: &std::collections::HashMap<String, String>) -> Option<&str> {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("x-magpie-sign-in"))
        .map(|(_, value)| value.trim())
        .filter(|value| !value.is_empty())
}

fn build_stream_response(
    host: Arc<ProviderHost>,
    stream_id: u64,
    rx: mpsc::UnboundedReceiver<HostMessage>,
    status: u16,
    headers: std::collections::HashMap<String, String>,
) -> Result<Response, (StatusCode, String)> {
    let status_code = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut builder = Response::builder().status(status_code);
    let mut has_content_type = false;
    for (name, value) in headers {
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "content-length"
                | "content-encoding"
                | "connection"
                | "keep-alive"
                | "transfer-encoding"
                | "trailer"
                | "upgrade"
                | "te"
                | "proxy-authenticate"
        ) || lower.starts_with("x-magpie-")
        {
            continue;
        }
        if lower == "content-type" {
            has_content_type = true;
        }
        if let Ok(header_value) = HeaderValue::from_str(&value) {
            builder = builder.header(lower, header_value);
        }
    }
    if !has_content_type {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    builder
        .body(Body::from_stream(HostBodyStream {
            rx,
            host,
            id: stream_id,
            finished: false,
        }))
        .map_err(|err| (StatusCode::BAD_GATEWAY, format!("构造插件响应失败：{err}")))
}

/// Streams host `chunk` messages as the HTTP response body and aborts the
/// host fetch when the client goes away.
struct HostBodyStream {
    rx: mpsc::UnboundedReceiver<HostMessage>,
    host: Arc<ProviderHost>,
    id: u64,
    finished: bool,
}

impl Stream for HostBodyStream {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        loop {
            match this.rx.poll_recv(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None) => {
                    this.finished = true;
                    return Poll::Ready(None);
                }
                Poll::Ready(Some(HostMessage::Head { .. })) => continue,
                Poll::Ready(Some(HostMessage::Chunk(bytes))) => {
                    let host = this.host.clone();
                    let id = this.id;
                    let credit = host_chunk_credit(bytes.len());
                    if let Ok(handle) = tokio::runtime::Handle::try_current() {
                        handle.spawn(async move { host.credit(id, credit).await });
                    }
                    return Poll::Ready(Some(Ok(Bytes::from(bytes))));
                }
                Poll::Ready(Some(HostMessage::Done)) => {
                    this.finished = true;
                    return Poll::Ready(None);
                }
                Poll::Ready(Some(HostMessage::Error(message))) => {
                    this.finished = true;
                    return Poll::Ready(Some(Err(std::io::Error::other(message))));
                }
            }
        }
    }
}

impl Drop for HostBodyStream {
    fn drop(&mut self) {
        if !self.finished {
            let host = self.host.clone();
            let id = self.id;
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move { host.abort(id).await });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentx_plugins::provider::ProviderAccountView;

    #[test]
    fn chunk_credit_covers_host_frame_overhead() {
        assert_eq!(host_chunk_credit(0), 2048);
        assert_eq!(host_chunk_credit(65_536), 65_536 + 2048);
    }

    #[test]
    fn workbuddy_media_models_get_expected_capabilities() {        assert_eq!(
            workbuddy_media_capability("workbuddy-ai", "hy-image-3.5"),
            Some("image_generation")
        );
        assert_eq!(
            workbuddy_media_capability("workbuddy-ai", "kling-video-v3"),
            Some("video_generation")
        );
        assert_eq!(
            workbuddy_media_capability("workbuddy-ai", "workbuddy-tts"),
            Some("text_to_speech")
        );
        assert_eq!(
            workbuddy_media_capability("workbuddy-ai", "workbuddy-transcribe"),
            Some("speech_to_text")
        );
        assert_eq!(
            workbuddy_media_capability("qwenwork", "workbuddy-tts"),
            None
        );
        // Chat models are left untouched.
        assert_eq!(
            workbuddy_media_capability("workbuddy-ai", "gpt-6.2-sol"),
            None
        );
    }

    #[test]
    fn muse_media_models_get_expected_capabilities() {
        assert_eq!(
            muse_media_capability("muse-image"),
            Some("image_generation")
        );
        assert_eq!(
            muse_media_capability("muse-image-2.0"),
            Some("image_generation")
        );
        assert_eq!(
            muse_media_capability("muse-video"),
            Some("video_generation")
        );
        assert_eq!(
            muse_media_capability("muse-video-2.0"),
            Some("video_generation")
        );
        // Chat models keep their regular capabilities.
        assert_eq!(muse_media_capability("muse-spark"), None);
        let chat = plugin_model_settings("muse", &ProviderModelView {
            id: "muse-spark".into(),
            ..Default::default()
        }, None);
        assert_eq!(chat.capabilities, vec!["tools"]);
        let image = plugin_model_settings("muse", &ProviderModelView {
            id: "muse-image".into(),
            ..Default::default()
        }, None);
        assert_eq!(image.capabilities, vec!["image_generation"]);
        let video = plugin_model_settings("muse", &ProviderModelView {
            id: "muse-video".into(),
            ..Default::default()
        }, None);
        assert_eq!(video.capabilities, vec!["video_generation"]);
        // Other providers are not affected by the Muse rule.
        let other = plugin_model_settings("qwenwork", &ProviderModelView {
            id: "muse-image".into(),
            ..Default::default()
        }, None);
        assert_eq!(other.capabilities, vec!["tools"]);
    }

    #[test]
    fn muse_unselected_media_models_remain_available_for_capabilities() {
        let provider = ProviderView {
            id: "muse".into(),
            name: "Muse".into(),
            npm: "@ai-sdk/openai-compatible".into(),
            signed_in: true,
            enabled: true,
            accounts: vec![ProviderAccountView {
                key: "muse".into(),
                ..Default::default()
            }],
            models: vec![
                ProviderModelView {
                    id: "muse-spark".into(),
                    api_id: "muse-spark".into(),
                    npm: "@ai-sdk/openai-compatible".into(),
                    selected: true,
                    inputs: vec!["text".into()],
                    protocol: "chat".into(),
                    ..Default::default()
                },
                ProviderModelView {
                    id: "muse-image".into(),
                    api_id: "muse-image".into(),
                    npm: "@ai-sdk/openai-compatible".into(),
                    selected: false,
                    image: true,
                    inputs: vec!["text".into(), "image".into()],
                    protocol: "chat".into(),
                    ..Default::default()
                },
                ProviderModelView {
                    id: "muse-video".into(),
                    api_id: "muse-video".into(),
                    npm: "@ai-sdk/openai-compatible".into(),
                    selected: false,
                    image: true,
                    inputs: vec!["text".into(), "image".into()],
                    protocol: "chat".into(),
                    ..Default::default()
                },
                ProviderModelView {
                    id: "muse-text-large".into(),
                    api_id: "muse-text-large".into(),
                    npm: "@ai-sdk/openai-compatible".into(),
                    selected: false,
                    protocol: "chat".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let catalog = ProviderCatalog {
            state: "ready".into(),
            providers: vec![provider],
            ..Default::default()
        };
        let virtuals = build_virtual_providers(&catalog, "http://127.0.0.1:1/bridge");
        let chat = virtuals
            .iter()
            .find(|item| item.id == "plugin-muse-chat")
            .expect("chat virtual provider");
        assert!(is_muse_virtual(chat));
        assert!(is_plugin_media_virtual(chat));
        assert_eq!(chat.models, vec!["muse/muse-spark"]);
        assert_eq!(
            chat.available_models,
            vec!["muse/muse-image", "muse/muse-video"]
        );
        assert_eq!(
            chat.model_map
                .get("muse/muse-image")
                .map(String::as_str),
            Some("muse-image")
        );
        assert_eq!(
            chat.model_map
                .get("muse/muse-video")
                .map(String::as_str),
            Some("muse-video")
        );
        assert!(chat
            .model_settings
            .get("muse/muse-image")
            .is_some_and(|settings| settings
                .capabilities
                .iter()
                .any(|cap| cap == "image_generation")));
        assert!(chat
            .model_settings
            .get("muse/muse-video")
            .is_some_and(|settings| settings
                .capabilities
                .iter()
                .any(|cap| cap == "video_generation")));
        assert!(!chat.available_models.iter().any(|item| item.contains("muse-text-large")));
    }

    #[test]
    fn request_base_follows_magpie_rules() {
        // Loader base wins, trailing slashes dropped.
        assert_eq!(
            plugin_request_base(
                "https://api.example.com/v1/",
                "https://other.example.com/v1",
                "https://provider.example.com",
                "@ai-sdk/openai-compatible",
                PluginProtocol::Chat
            ),
            "https://api.example.com/v1"
        );
        // Model URL, provider API and npm default as fallbacks.
        assert_eq!(
            plugin_request_base(
                "",
                "https://model.example.com/v1",
                "https://provider.example.com",
                "@ai-sdk/anthropic",
                PluginProtocol::Anthropic
            ),
            "https://model.example.com/v1"
        );
        assert_eq!(
            plugin_request_base(
                "",
                "",
                "https://provider.example.com/",
                "x",
                PluginProtocol::Chat
            ),
            "https://provider.example.com"
        );
        assert_eq!(
            plugin_request_base("", "", "", "@ai-sdk/deepseek", PluginProtocol::Chat),
            "https://api.deepseek.com/v1"
        );
        // Anthropic model on /v1 under a loader base without /v1 gets /v1.
        assert_eq!(
            plugin_request_base(
                "https://api.githubcopilot.com",
                "https://api.githubcopilot.com/v1",
                "x",
                "@ai-sdk/anthropic",
                PluginProtocol::Anthropic
            ),
            "https://api.githubcopilot.com/v1"
        );
        // Non-Anthropic models keep the loader base as is.
        assert_eq!(
            plugin_request_base(
                "https://api.example.com",
                "https://api.example.com/v1",
                "x",
                "@ai-sdk/openai-compatible",
                PluginProtocol::Chat
            ),
            "https://api.example.com"
        );
    }

    #[test]
    fn virtual_providers_carry_advanced_settings() {
        let provider = ProviderView {
            id: "demo".into(),
            name: "Demo".into(),
            npm: "@ai-sdk/openai-compatible".into(),
            signed_in: true,
            enabled: true,
            accounts: vec![ProviderAccountView {
                key: "acc".into(),
                ..Default::default()
            }],
            models: vec![ProviderModelView {
                id: "m1".into(),
                api_id: "m1".into(),
                npm: "@ai-sdk/openai-compatible".into(),
                selected: true,
                protocol: "chat".into(),
                ..Default::default()
            }],
            headers: std::collections::HashMap::from([("X-Trace".into(), "on".into())]),
            extra_body: std::collections::HashMap::from([("service_tier".into(), json!("flex"))]),
            client_identity: agentx_core::ClientIdentity::Codex,
            ..Default::default()
        };
        let catalog = ProviderCatalog {
            state: "ready".into(),
            providers: vec![provider],
            ..Default::default()
        };
        let virtuals = build_virtual_providers(&catalog, "http://127.0.0.1:1/bridge");
        assert_eq!(virtuals.len(), 1);
        let virtual_provider = &virtuals[0];
        assert_eq!(
            virtual_provider.headers.get("X-Trace").map(String::as_str),
            Some("on")
        );
        assert_eq!(
            virtual_provider.extra_body.get("service_tier"),
            Some(&json!("flex"))
        );
        assert_eq!(
            virtual_provider.client_identity,
            agentx_core::ClientIdentity::Codex
        );
    }

    #[test]
    fn workbuddy_unselected_media_models_remain_available_for_capabilities() {
        let provider = ProviderView {
            id: "workbuddy-ai".into(),
            name: "WorkBuddy AI".into(),
            npm: "@ai-sdk/openai-compatible".into(),
            signed_in: true,
            enabled: true,
            accounts: vec![ProviderAccountView {
                key: "acc".into(),
                ..Default::default()
            }],
            models: vec![
                ProviderModelView {
                    id: "hy4.1-flash".into(),
                    api_id: "hy4.1-flash".into(),
                    npm: "@ai-sdk/openai-compatible".into(),
                    selected: true,
                    protocol: "chat".into(),
                    ..Default::default()
                },
                ProviderModelView {
                    id: "kling-video-v3".into(),
                    api_id: "kling-video-v3".into(),
                    npm: "@ai-sdk/openai-compatible".into(),
                    selected: false,
                    protocol: "chat".into(),
                    ..Default::default()
                },
                ProviderModelView {
                    id: "hy-image-3.5".into(),
                    api_id: "hy-image-3.5".into(),
                    npm: "@ai-sdk/openai-compatible".into(),
                    selected: false,
                    protocol: "chat".into(),
                    ..Default::default()
                },
                ProviderModelView {
                    id: "gpt-6-plain".into(),
                    api_id: "gpt-6-plain".into(),
                    npm: "@ai-sdk/openai-compatible".into(),
                    selected: false,
                    protocol: "chat".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let catalog = ProviderCatalog {
            state: "ready".into(),
            providers: vec![provider],
            ..Default::default()
        };
        let virtuals = build_virtual_providers(&catalog, "http://127.0.0.1:1/bridge");
        let chat = virtuals
            .iter()
            .find(|item| item.id == "plugin-workbuddy-ai-chat")
            .expect("chat virtual provider");
        assert_eq!(chat.models, vec!["workbuddy-ai/hy4.1-flash"]);
        assert_eq!(
            chat.available_models,
            vec![
                "workbuddy-ai/kling-video-v3",
                "workbuddy-ai/hy-image-3.5"
            ]
        );
        assert_eq!(
            chat.model_map
                .get("workbuddy-ai/kling-video-v3")
                .map(String::as_str),
            Some("kling-video-v3")
        );
        assert!(chat
            .model_settings
            .get("workbuddy-ai/kling-video-v3")
            .is_some_and(|settings| settings
                .capabilities
                .iter()
                .any(|cap| cap == "video_generation")));
        assert!(!chat.available_models.iter().any(|item| item.contains("gpt-6")));
    }

    #[test]
    fn groups_models_by_protocol_with_primary_first() {
        let provider = ProviderView {
            id: "workbuddy".into(),
            name: "WorkBuddy".into(),
            npm: "@ai-sdk/openai-compatible".into(),
            models: vec![
                ProviderModelView {
                    id: "chat-1".into(),
                    api_id: "chat-1".into(),
                    npm: "@ai-sdk/openai-compatible".into(),
                    protocol: "chat".into(),
                    ..Default::default()
                },
                ProviderModelView {
                    id: "claude-1".into(),
                    api_id: "claude-1".into(),
                    npm: "@ai-sdk/anthropic".into(),
                    protocol: "anthropic".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let groups = provider_groups(&provider);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, PluginProtocol::Chat);
        assert_eq!(groups[0].1[0].id, "chat-1");
        assert_eq!(groups[1].0, PluginProtocol::Anthropic);
        assert_eq!(groups[1].1[0].id, "claude-1");
    }

    #[test]
    fn plugin_model_settings_fall_back_to_catalog_metadata() {
        let model = ProviderModelView {
            id: "deepseek-v4".into(),
            context: 1_048_576,
            output: 384_000,
            reasoning: true,
            image: true,
            inputs: vec!["text".into(), "image".into()],
            variants: vec!["none".into(), "low".into(), "high".into(), "extra".into()],
            ..Default::default()
        };
        let settings = plugin_model_settings("qwenwork", &model, None);
        assert_eq!(settings.context_window, Some(1_048_576));
        assert_eq!(settings.max_output, Some(384_000));
        assert_eq!(settings.input_types, vec!["text", "image"]);
        assert_eq!(settings.capabilities, vec!["tools", "reasoning"]);
        assert_eq!(settings.reasoning_efforts, vec!["off", "low", "high"]);

        // 用户覆盖优先，未覆盖的字段继续用插件目录值
        let over = ProviderModelSettings {
            context_window: Some(200_000),
            reasoning_efforts: vec!["medium".into()],
            ..Default::default()
        };
        let merged = plugin_model_settings("qwenwork", &model, Some(&over));
        assert_eq!(merged.context_window, Some(200_000));
        assert_eq!(merged.max_output, Some(384_000));
        assert_eq!(merged.reasoning_efforts, vec!["medium"]);
        assert_eq!(merged.capabilities, vec!["tools", "reasoning"]);

        // 插件声明非推理模型时，即使名称像推理模型也不应被推断成推理模型
        let plain = ProviderModelView {
            id: "gpt-6-plain".into(),
            context: 128_000,
            reasoning: false,
            ..Default::default()
        };
        let settings = plugin_model_settings("qwenwork", &plain, None);
        assert_eq!(settings.context_window, Some(128_000));
        assert_eq!(settings.input_types, vec!["text"]);
        assert_eq!(settings.capabilities, vec!["tools"]);
        assert!(settings.reasoning_efforts.is_empty());
    }

    #[test]
    fn plugin_model_overrides_move_protocol_group_and_client_identity() {
        let provider = ProviderView {
            id: "workbuddy".into(),
            npm: "@ai-sdk/openai-compatible".into(),
            models: vec![
                ProviderModelView {
                    id: "chat-model".into(),
                    api_id: "chat-model".into(),
                    npm: "@ai-sdk/openai-compatible".into(),
                    protocol: "chat".into(),
                    ..Default::default()
                },
                ProviderModelView {
                    id: "claude-model".into(),
                    api_id: "claude-model".into(),
                    npm: "@ai-sdk/anthropic".into(),
                    protocol: "anthropic".into(),
                    ..Default::default()
                },
            ],
            model_settings: std::collections::HashMap::from([(
                "chat-model".to_string(),
                ProviderModelSettings {
                    protocol: Some(PluginProtocol::Anthropic),
                    client_identity: Some(agentx_core::ClientIdentity::ClaudeCode),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        let groups = provider_groups(&provider);
        let chat_models = groups
            .iter()
            .find(|(proto, _)| *proto == PluginProtocol::Chat)
            .map(|(_, models)| models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>());
        let anthropic_models = groups
            .iter()
            .find(|(proto, _)| *proto == PluginProtocol::Anthropic)
            .map(|(_, models)| models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>());
        assert!(chat_models.is_none());
        assert_eq!(anthropic_models, Some(vec!["chat-model", "claude-model"]));

        // 被改到 Anthropic 的 chat-model 走该协议第一个模型（claude-model）
        // 的包与地址，而不是自己的 openai-compatible 包。
        assert_eq!(
            route_model_for(&provider, &provider.models[0], PluginProtocol::Anthropic).id,
            "claude-model"
        );
        assert_eq!(
            route_model_for(&provider, &provider.models[0], PluginProtocol::Chat).id,
            "chat-model"
        );

        let settings = plugin_model_settings(
            "workbuddy",
            &provider.models[0],
            provider.model_settings.get("chat-model"),
        );
        assert_eq!(
            settings.client_identity,
            Some(agentx_core::ClientIdentity::ClaudeCode)
        );
    }

    #[test]
    fn virtual_providers_expose_configured_model_aliases() {
        let mut provider = ProviderView {
            id: "workbuddy".into(),
            name: "WorkBuddy".into(),
            npm: "@ai-sdk/openai-compatible".into(),
            signed_in: true,
            enabled: true,
            accounts: vec![agentx_plugins::provider::ProviderAccountView {
                key: "workbuddy".into(),
                ..Default::default()
            }],
            models: vec![ProviderModelView {
                id: "chat-model".into(),
                api_id: "chat-model".into(),
                name: "Chat Model".into(),
                npm: "@ai-sdk/openai-compatible".into(),
                protocol: "chat".into(),
                selected: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        provider.model_settings.insert(
            "chat-model".into(),
            ProviderModelSettings {
                aliases: vec!["chat-alias".into()],
                ..Default::default()
            },
        );
        let catalog = ProviderCatalog {
            state: "ready".into(),
            providers: vec![provider],
            ..Default::default()
        };
        let virtuals = build_virtual_providers(&catalog, "http://127.0.0.1:3426/bridge");
        assert_eq!(virtuals.len(), 1);
        let chat = &virtuals[0];
        assert_eq!(
            chat.model_map.get("workbuddy/chat-alias").map(String::as_str),
            Some("chat-model")
        );
        assert_eq!(
            chat.model_settings.get("workbuddy/chat-alias"),
            chat.model_settings.get("workbuddy/chat-model")
        );
        assert!(chat.model_settings.contains_key("workbuddy/chat-alias"));
    }

    #[test]
    fn loopback_host_maps_wildcard_binds() {
        assert_eq!(loopback_host("0.0.0.0"), "127.0.0.1");
        assert_eq!(loopback_host("::"), "127.0.0.1");
        assert_eq!(loopback_host("127.0.0.1"), "127.0.0.1");
        assert_eq!(loopback_host("192.168.1.8"), "192.168.1.8");
        assert_eq!(loopback_host("::1"), "[::1]");
    }

    #[test]
    fn reads_magpie_sign_in_header_case_insensitively() {
        let headers = std::collections::HashMap::from([
            ("content-type".to_string(), "application/json".to_string()),
            ("x-magpie-sign-in".to_string(), "expired".to_string()),
        ]);
        assert_eq!(sign_in_header(&headers), Some("expired"));
        let headers = std::collections::HashMap::from([(
            "X-Magpie-Sign-In".to_string(),
            "renewed".to_string(),
        )]);
        assert_eq!(sign_in_header(&headers), Some("renewed"));
        let headers = std::collections::HashMap::new();
        assert_eq!(sign_in_header(&headers), None);
    }
}
