//! Capability routing and unified adapters for vision, media, speech and web
//! search. All upstream calls reuse the configured providers' credentials,
//! headers, extra body, security guard and usage accounting.

pub(crate) mod mcp;
pub(crate) mod media;
pub(crate) mod search;
pub(crate) mod vision;

use std::collections::HashMap;
use std::sync::Mutex as StdMutex;
use std::time::Duration;

use agentx_config::{AppConfig, AuthMode, CapabilityTarget, ProviderConfig};
use agentx_core::routing::{select_provider, ProviderTarget};
use agentx_core::Protocol;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use crate::AppState;

#[derive(Debug, Clone)]
pub(crate) struct CapError {
    pub status: StatusCode,
    pub message: String,
}

impl CapError {
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: message.into(),
        }
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            message: message.into(),
        }
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            message: message.into(),
        }
    }

    pub fn bad_gateway(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            message: message.into(),
        }
    }
}

impl IntoResponse for CapError {
    fn into_response(self) -> Response {
        let body = Json(json!({
            "error": {
                "message": self.message,
                "type": "capability_error",
            }
        }));
        (self.status, body).into_response()
    }
}

/// Small in-process state shared by capability adapters (search API key
/// rotation and serialized media job files).
#[derive(Default)]
pub(crate) struct CapabilityRuntime {
    pub search_cursors: StdMutex<HashMap<String, usize>>,
    pub media_lock: tokio::sync::Mutex<()>,
}

pub(crate) struct ResolvedModel {
    pub provider: ProviderConfig,
    pub target: ProviderTarget,
    /// Qualified model reference used in usage records.
    pub value: String,
}

pub(crate) async fn all_providers(state: &AppState, cfg: &AppConfig) -> Vec<ProviderConfig> {
    let mut providers = cfg.providers.clone();
    providers.extend(crate::plugin_bridge::virtual_providers_with_config(state, cfg).await);
    providers
}

fn is_virtual_provider(provider: &ProviderConfig) -> bool {
    provider.base_url.contains("/__plugin_bridge/")
}

fn model_short<'a>(provider: &ProviderConfig, model: &'a str) -> &'a str {
    let prefix = format!("{}/", provider.id);
    model.strip_prefix(&prefix).unwrap_or(model)
}

fn model_settings_for<'a>(
    provider: &'a ProviderConfig,
    model: &str,
) -> Option<&'a agentx_config::ModelSettings> {
    provider
        .model_settings
        .get(model)
        .or_else(|| provider.model_settings.get(model_short(provider, model)))
}

fn model_has_tag(provider: &ProviderConfig, model: &str, tag: &str) -> bool {
    model_settings_for(provider, model)
        .is_some_and(|settings| settings.capabilities.iter().any(|value| value == tag))
}

pub(crate) fn effective_input_types(provider: &ProviderConfig, model: &str) -> Vec<String> {
    if let Some(settings) = model_settings_for(provider, model) {
        if !settings.input_types.is_empty() {
            return settings.input_types.clone();
        }
    }
    let short = model_short(provider, model);
    agentx_plugins::models_dev::lookup_meta(short)
        .map(|meta| meta.input_types.clone())
        .unwrap_or_default()
}

fn model_accepts_image(provider: &ProviderConfig, model: &str) -> bool {
    effective_input_types(provider, model)
        .iter()
        .any(|value| value == "image")
}

pub(crate) const MEDIA_CAPABILITIES: [&str; 4] = [
    "image_generation",
    "video_generation",
    "speech_to_text",
    "text_to_speech",
];

/// Candidate models for a provider: enabled chat models first, then models
/// from the fetched catalog that were not ticked in the provider editor.
/// The boolean marks whether the model is enabled for chat routing.
pub(crate) fn provider_model_candidates(provider: &ProviderConfig) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = provider
        .models
        .iter()
        .cloned()
        .map(|model| (model, true))
        .collect();
    for model in &provider.available_models {
        if !provider.models.iter().any(|item| item == model) {
            out.push((model.clone(), false));
        }
    }
    out
}

fn catalog_media_capabilities(provider: &ProviderConfig, model: &str) -> Vec<String> {
    let short = model_short(provider, model);
    let mut caps = Vec::new();
    if let Some(meta) = agentx_plugins::models_dev::lookup_meta(short) {
        for cap in MEDIA_CAPABILITIES {
            if meta.capabilities.iter().any(|value| value == cap) {
                caps.push(cap.to_string());
            }
        }
    }
    for cap in MEDIA_CAPABILITIES {
        if !caps.iter().any(|value| value == cap) && heuristic_matches(short, cap) {
            caps.push(cap.to_string());
        }
    }
    caps
}

/// Merges explicit model settings with the bundled models.dev metadata used
/// for capability filtering (the same rule Magpie uses for its model pickers).
pub(crate) fn effective_model_meta(
    provider: &ProviderConfig,
    model: &str,
) -> (Vec<String>, Vec<String>) {
    let settings = model_settings_for(provider, model);
    let short = model_short(provider, model);
    let catalog = agentx_plugins::models_dev::lookup_meta(short);
    let input_types = effective_input_types(provider, model);
    let mut capabilities = match settings {
        Some(settings) if !settings.capabilities.is_empty() => settings.capabilities.clone(),
        _ => catalog
            .map(|meta| meta.capabilities.clone())
            .unwrap_or_default(),
    };
    for cap in catalog_media_capabilities(provider, model) {
        if !capabilities.iter().any(|value| value == &cap) {
            capabilities.push(cap);
        }
    }
    (input_types, capabilities)
}

fn heuristic_matches(model: &str, capability: &str) -> bool {
    let id = model.to_ascii_lowercase();
    let short = id.rsplit('/').next().unwrap_or(&id);
    match capability {
        "image_generation" => [
            "image",
            "dall-e",
            "dalle",
            "flux",
            "seedream",
            "imagen",
            "z-image",
            "hy-image",
            "h3-image",
            "midjourney",
        ]
        .iter()
        .any(|marker| short.contains(marker)),
        "video_generation" => [
            "video", "sora", "veo", "kling", "seedance", "cogvideo", "hailuo", "runway", "pika",
        ]
        .iter()
        .any(|marker| short.contains(marker)),
        "speech_to_text" => [
            "whisper",
            "transcribe",
            "transcription",
            "asr",
            "sensevoice",
        ]
        .iter()
        .any(|marker| short.contains(marker)),
        "text_to_speech" => ["tts", "text-to-speech", "cosyvoice", "speech"]
            .iter()
            .any(|marker| short.contains(marker)),
        _ => false,
    }
}

pub(crate) fn capability_value(provider: &ProviderConfig, model: &str) -> String {
    if model.starts_with(&format!("{}/", provider.id))
        && provider.base_url.contains("/__plugin_bridge/")
    {
        model.to_string()
    } else {
        format!("{}/{}", provider.id, model)
    }
}

/// Lists enabled models that satisfy a capability. Explicit capability tags
/// win; model-name heuristics are only used when no model is tagged.
pub(crate) fn capability_candidates(
    providers: &[ProviderConfig],
    capability: &str,
) -> Vec<(String, String)> {
    let mut tagged = Vec::new();
    let mut heuristics = Vec::new();
    let include_available = MEDIA_CAPABILITIES.contains(&capability);
    for provider in providers.iter().filter(|provider| provider.enabled) {
        let virtual_media = is_virtual_provider(provider)
            && crate::plugin_bridge::is_plugin_media_virtual(provider);
        if is_virtual_provider(provider) && capability != "vision" && !virtual_media {
            continue;
        }
        if provider.auth_mode == AuthMode::Subscription && capability != "vision" {
            continue;
        }
        let candidates: Vec<(String, bool)> = if include_available {
            provider_model_candidates(provider)
        } else {
            provider
                .models
                .iter()
                .cloned()
                .map(|model| (model, true))
                .collect()
        };
        for (model_owned, _) in candidates {
            let model = model_owned.as_str();
            if capability == "vision" {
                if model_accepts_image(provider, model) {
                    tagged.push((capability_value(provider, model), provider.name.clone()));
                }
                continue;
            }
            if model_has_tag(provider, model, capability) {
                tagged.push((capability_value(provider, model), provider.name.clone()));
            } else if capability != "web_search"
                && catalog_media_capabilities(provider, model)
                    .iter()
                    .any(|value| value == capability)
            {
                heuristics.push((capability_value(provider, model), provider.name.clone()));
            }
        }
    }
    let mut out = tagged;
    if capability != "web_search" {
        for item in heuristics {
            if !out.iter().any(|existing| existing.0 == item.0) {
                out.push(item);
            }
        }
    }
    out
}

pub(crate) async fn resolve_model(
    state: &AppState,
    cfg: &AppConfig,
    providers: &[ProviderConfig],
    target: &CapabilityTarget,
    capability: &str,
    label: &str,
) -> Result<ResolvedModel, CapError> {
    match target {
        CapabilityTarget::Off => Err(CapError::forbidden(format!("{label}已关闭"))),
        CapabilityTarget::Model(value) => {
            let value = value.trim();
            let target = select_exact_model(providers, value).ok_or_else(|| {
                CapError::bad_request(format!(
                    "{label}「{value}」不可用，请检查供应商和模型是否已启用"
                ))
            })?;
            let provider = providers
                .iter()
                .find(|provider| provider.id == target.provider.id)
                .cloned()
                .ok_or_else(|| CapError::bad_request(format!("{label}的供应商未配置")))?;
            if is_virtual_provider(&provider)
                && capability != "vision"
                && !crate::plugin_bridge::is_plugin_media_virtual(&provider)
            {
                return Err(CapError::bad_request(format!(
                    "{label}暂不支持内置订阅供应商的媒体接口，请在能力设置中选择自定义 API 供应商模型"
                )));
            }
            if provider.auth_mode == AuthMode::Subscription && capability != "vision" {
                return Err(CapError::bad_request(format!(
                    "{label}暂不支持订阅账号模型，请选择自定义 API 供应商模型"
                )));
            }
            Ok(ResolvedModel {
                provider,
                target,
                value: value.to_string(),
            })
        }
        CapabilityTarget::Auto => {
            let candidates = capability_candidates(providers, capability);
            let Some((value, _)) = candidates.first() else {
                return Err(CapError::unavailable(format!(
                    "未找到可用的{label}，请在模型的「高级设置」中标记对应能力，或手动指定{label}"
                )));
            };
            let target = select_exact_model(providers, value)
                .ok_or_else(|| CapError::unavailable(format!("未找到可用的{label}：{value}")))?;
            let provider = providers
                .iter()
                .find(|provider| provider.id == target.provider.id)
                .cloned()
                .ok_or_else(|| CapError::unavailable(format!("{label}的供应商未配置")))?;
            let _ = state;
            let _ = cfg;
            Ok(ResolvedModel {
                provider,
                target,
                value: value.clone(),
            })
        }
    }
}

fn select_exact_model(providers: &[ProviderConfig], value: &str) -> Option<ProviderTarget> {
    let endpoints: Vec<_> = providers
        .iter()
        .filter(|provider| provider.enabled)
        .map(ProviderConfig::to_endpoint)
        .collect();
    // First match an exact listed model (covers plugin virtual qualified names),
    // including unselected WorkBuddy media models kept in available_models.
    if let Some(provider) = providers
        .iter()
        .filter(|provider| provider.enabled)
        .find(|provider| {
            provider.models.iter().any(|model| model == value)
                || (is_virtual_provider(provider)
                    && provider.available_models.iter().any(|model| model == value))
        })
    {
        return select_provider(&endpoints, value).ok().map(|mut target| {
            target.provider.id = provider.id.clone();
            target
        });
    }
    // Then a qualified `provider/model` reference whose model is listed,
    // available in the fetched catalog (media models need not be ticked for
    // chat), or mapped.
    let (provider_id, model) = value.split_once('/')?;
    let provider = providers
        .iter()
        .find(|provider| provider.enabled && provider.id == provider_id)?;
    let listed = provider.models.iter().any(|item| item == model)
        || provider.available_models.iter().any(|item| item == model)
        || provider.model_map.contains_key(model);
    if !listed {
        return None;
    }
    select_provider(&endpoints, value).ok()
}

/// Selects a concrete model candidate for an explicit capability target or
/// auto selection. Used by vision's fallback chain.
pub(crate) fn capability_chain(
    providers: &[ProviderConfig],
    target: &CapabilityTarget,
    capability: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    if let CapabilityTarget::Model(value) = target {
        let value = value.trim();
        if !value.is_empty() {
            out.push(value.to_string());
        }
    }
    for (value, _) in capability_candidates(providers, capability) {
        if !out.contains(&value) {
            out.push(value);
        }
    }
    out
}

pub(crate) fn model_supports_image(provider: &ProviderConfig, model: &str) -> Option<bool> {
    if let Some(settings) = model_settings_for(provider, model) {
        if !settings.input_types.is_empty() {
            return Some(settings.input_types.iter().any(|value| value == "image"));
        }
    }
    let short = model_short(provider, model);
    agentx_plugins::models_dev::lookup_meta(short)
        .filter(|meta| !meta.input_types.is_empty())
        .map(agentx_plugins::models_dev::ModelMeta::accepts_image)
}

pub(crate) fn provider_media_base(provider: &ProviderConfig) -> Result<&str, CapError> {
    if is_virtual_provider(provider) {
        return Err(CapError::bad_request(
            "内置订阅供应商暂不支持媒体接口，请选择自定义 API 供应商模型",
        ));
    }
    if provider.auth_mode == AuthMode::Subscription {
        return Err(CapError::bad_request(
            "订阅账号供应商暂不支持媒体接口，请选择自定义 API 供应商模型",
        ));
    }
    let base = if !provider.base_url.trim().is_empty() {
        provider.base_url.trim()
    } else {
        provider
            .base_urls
            .get("openai")
            .or_else(|| provider.base_urls.get("responses"))
            .map(String::as_str)
            .unwrap_or("")
    };
    if base.is_empty() {
        return Err(CapError::bad_request(format!(
            "供应商「{}」未配置 Base URL",
            provider.name
        )));
    }
    Ok(base)
}

pub(crate) fn openai_media_url(base_url: &str, path: &str) -> String {
    let mut base = base_url.trim().trim_end_matches('/').to_string();
    for suffix in ["/chat/completions", "/responses", "/messages"] {
        if let Some(trimmed) = base.strip_suffix(suffix) {
            base = trimmed.trim_end_matches('/').to_string();
            break;
        }
    }
    let last = base.rsplit('/').next().unwrap_or("");
    let has_version =
        last.len() >= 2 && last.starts_with('v') && last[1..].chars().all(|ch| ch.is_ascii_digit());
    if has_version {
        format!("{base}{path}")
    } else {
        format!("{base}/v1{path}")
    }
}

pub(crate) fn provider_auth_headers(
    state: &AppState,
    provider: &ProviderConfig,
) -> Vec<(String, String)> {
    let key = if provider.api_keys.is_empty() {
        String::new()
    } else {
        let start = state.next_key_start(&provider.id, provider.api_keys.len());
        provider.api_keys[start].clone()
    };
    let protocol = match provider.protocol {
        Protocol::Gemini => Protocol::OpenAi,
        other => other,
    };
    protocol.auth_headers_with(&key, &provider.headers)
}

pub(crate) fn inspect_outbound(
    state: &AppState,
    cfg: &AppConfig,
    provider_id: &str,
    body: &mut Value,
) -> Result<Option<agentx_usage::SecurityRecord>, CapError> {
    match state
        .inner
        .security
        .inspect_request(&cfg.security, provider_id, body, 0)
    {
        crate::security::GuardOutcome::Allow(record) => Ok(record),
        crate::security::GuardOutcome::Block { message, .. } => Err(CapError::forbidden(message)),
    }
}

pub(crate) fn request_timeout(cfg: &AppConfig, secs: Option<u64>) -> Duration {
    Duration::from_secs(secs.unwrap_or(cfg.gateway.request_timeout_secs.max(5)))
}

pub(crate) async fn record_capability_usage(
    state: &AppState,
    kind: &str,
    provider_id: &str,
    model: &str,
    started: std::time::Instant,
    status: u16,
    error: Option<&str>,
) {
    let record = agentx_usage::UsageRecord {
        timestamp_ms: crate::now_ms(),
        kind: kind.to_string(),
        inbound_protocol: None,
        upstream_protocol: None,
        request_id: None,
        provider_id: provider_id.to_string(),
        model: model.to_string(),
        upstream_model: model.to_string(),
        stream: false,
        status,
        duration_ms: started.elapsed().as_millis() as u64,
        prompt_tokens: 0,
        completion_tokens: 0,
        total_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        error: error.map(str::to_string),
        agent: Some(format!("agentx-{kind}")),
        account: None,
        reasoning_effort: None,
        first_token_ms: None,
        security: None,
    };
    if let Err(err) = state.inner.usage_store.append(&record).await {
        tracing::warn!(%err, "failed to append capability usage record");
    }
}

/// Directory holding generated media files and the video job index.
pub(crate) fn media_dir(state: &AppState) -> std::path::PathBuf {
    state
        .inner
        .usage_store
        .path()
        .parent()
        .map(|path| path.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("media")
}

/// Directory holding cached vision descriptions.
pub(crate) fn vision_cache_dir(state: &AppState) -> std::path::PathBuf {
    state
        .inner
        .usage_store
        .path()
        .parent()
        .map(|path| path.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("vision-cache")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(id: &str, base_url: &str, models: Vec<&str>) -> ProviderConfig {
        ProviderConfig {
            id: id.to_string(),
            name: id.to_string(),
            protocol: Protocol::OpenAi,
            base_url: base_url.to_string(),
            base_urls: HashMap::new(),
            auth_mode: AuthMode::ApiKey,
            subscription_kind: None,
            api_keys: vec!["sk-test".into()],
            accounts: Vec::new(),
            models: models.into_iter().map(str::to_string).collect(),
            available_models: Vec::new(),
            model_map: HashMap::new(),
            model_settings: HashMap::new(),
            enabled: true,
            accent: "#6E73F7".to_string(),
            headers: HashMap::new(),
            extra_body: HashMap::new(),
            client_identity: Default::default(),
        }
    }

    #[test]
    fn unselected_muse_media_model_resolves_for_explicit_and_auto_targets() {
        let mut muse = provider(
            "plugin-muse-chat",
            "http://127.0.0.1:9/__plugin_bridge/token/muse/chat/v1",
            vec!["muse/muse-spark"],
        );
        muse.available_models = vec!["muse/muse-image".into(), "muse/muse-video".into()];
        muse.model_map
            .insert("muse/muse-image".into(), "muse-image".into());
        muse.model_map
            .insert("muse/muse-video".into(), "muse-video".into());
        muse.model_settings.insert(
            "muse/muse-image".into(),
            agentx_config::ModelSettings {
                capabilities: vec!["image_generation".into()],
                ..Default::default()
            },
        );
        muse.model_settings.insert(
            "muse/muse-video".into(),
            agentx_config::ModelSettings {
                capabilities: vec!["video_generation".into()],
                ..Default::default()
            },
        );
        let providers = vec![muse];

        let explicit_image = select_exact_model(&providers, "muse/muse-image")
            .expect("explicit image target should resolve");
        assert_eq!(explicit_image.provider.id, "plugin-muse-chat");
        assert_eq!(explicit_image.upstream_model, "muse-image");
        let explicit_video = select_exact_model(&providers, "muse/muse-video")
            .expect("explicit video target should resolve");
        assert_eq!(explicit_video.upstream_model, "muse-video");

        let image_candidates = capability_candidates(&providers, "image_generation");
        assert!(image_candidates
            .iter()
            .any(|(id, _)| id.ends_with("muse/muse-image")));
        let video_candidates = capability_candidates(&providers, "video_generation");
        assert!(video_candidates
            .iter()
            .any(|(id, _)| id.ends_with("muse/muse-video")));
        let auto = select_exact_model(&providers, &video_candidates[0].0)
            .expect("auto candidate should resolve");
        assert_eq!(auto.provider.id, "plugin-muse-chat");
        assert_eq!(auto.upstream_model, "muse-video");
    }

    #[test]
    fn unselected_workbuddy_media_model_resolves_for_explicit_and_auto_targets() {
        let mut wb = provider(
            "plugin-workbuddy-ai-chat",
            "http://127.0.0.1:9/__plugin_bridge/token/workbuddy-ai/chat/v1",
            vec!["workbuddy-ai/hy4.1-flash"],
        );
        wb.available_models = vec!["workbuddy-ai/kling-video-v3".into()];
        wb.model_map
            .insert("workbuddy-ai/kling-video-v3".into(), "kling-video-v3".into());
        wb.model_settings.insert(
            "workbuddy-ai/kling-video-v3".into(),
            agentx_config::ModelSettings {
                capabilities: vec!["video_generation".into()],
                ..Default::default()
            },
        );
        let providers = vec![wb];

        let explicit = select_exact_model(&providers, "workbuddy-ai/kling-video-v3")
            .expect("explicit target should resolve");
        assert_eq!(explicit.provider.id, "plugin-workbuddy-ai-chat");
        assert_eq!(explicit.upstream_model, "kling-video-v3");

        let candidates = capability_candidates(&providers, "video_generation");
        assert_eq!(candidates.len(), 1);
        assert!(candidates[0].0.contains("kling-video-v3"));
        let auto = select_exact_model(&providers, &candidates[0].0)
            .expect("auto candidate should resolve");
        assert_eq!(auto.upstream_model, "kling-video-v3");
    }
}
