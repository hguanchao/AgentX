use agentx_config::{
    normalize_api_keys, AuthMode, CapabilitiesConfig, CapabilityTarget, SearchApiConfig,
    SearchApiKind, SearchProviderChoice,
};
use axum::extract::State;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SearchApiView {
    id: String,
    kind: SearchApiKind,
    name: String,
    base_url: String,
    enabled: bool,
    api_key_previews: Vec<String>,
    api_key_count: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SearchView {
    prefer: agentx_config::SearchPreference,
    provider: SearchProviderChoice,
    native_models: agentx_config::NativeSearchMode,
    result_count: u8,
    web_content_limit: u32,
    apis: Vec<SearchApiView>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CapabilityModelView {
    value: String,
    provider_id: String,
    provider_name: String,
    model: String,
    input_types: Vec<String>,
    capabilities: Vec<String>,
    accent: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CapabilitiesView {
    vision: CapabilityTarget,
    image: CapabilityTarget,
    video: CapabilityTarget,
    speech_to_text: CapabilityTarget,
    text_to_speech: CapabilityTarget,
    image_resolution: String,
    image_timeout_secs: u64,
    search: SearchView,
}

fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.trim().chars().collect();
    if chars.len() <= 4 {
        return "••••".to_string();
    }
    let prefix: String = chars.iter().take(3).collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}••••{suffix}")
}

fn view(cfg: &CapabilitiesConfig) -> CapabilitiesView {
    CapabilitiesView {
        vision: cfg.vision.clone(),
        image: cfg.image.clone(),
        video: cfg.video.clone(),
        speech_to_text: cfg.speech_to_text.clone(),
        text_to_speech: cfg.text_to_speech.clone(),
        image_resolution: cfg.image_resolution.clone(),
        image_timeout_secs: cfg.image_timeout_secs,
        search: SearchView {
            prefer: cfg.search.prefer,
            provider: cfg.search.provider.clone(),
            native_models: cfg.search.native_models,
            result_count: cfg.search.result_count,
            web_content_limit: cfg.search.web_content_limit,
            apis: cfg
                .search
                .apis
                .iter()
                .map(|api| SearchApiView {
                    id: api.id.clone(),
                    kind: api.kind,
                    name: api.name.clone(),
                    base_url: api.base_url.clone(),
                    enabled: api.enabled,
                    api_key_previews: api.api_keys.iter().map(|key| mask_key(key)).collect(),
                    api_key_count: api.api_keys.len(),
                })
                .collect(),
        },
    }
}

async fn available_models(state: &AppState) -> Vec<CapabilityModelView> {
    let cfg = state.config_snapshot().await;
    let mut providers = cfg.providers.clone();
    providers.extend(crate::plugin_bridge::virtual_providers_with_config(state, &cfg).await);
    let mut out = Vec::new();
    for provider in providers.into_iter().filter(|provider| provider.enabled) {
        let is_virtual = provider.base_url.contains("/__plugin_bridge/");
        let workbuddy_media = crate::plugin_bridge::is_workbuddy_virtual(&provider);
        let restricted =
            (is_virtual && !workbuddy_media) || provider.auth_mode == AuthMode::Subscription;
        for (model, chat_enabled) in crate::capabilities::provider_model_candidates(&provider) {
            let (mut input_types, mut capabilities) =
                crate::capabilities::effective_model_meta(&provider, &model);
            // Media and speech adapters only route custom API-key providers;
            // subscription/plugin models stay selectable for vision only.
            if restricted {
                capabilities
                    .retain(|cap| !crate::capabilities::MEDIA_CAPABILITIES.contains(&cap.as_str()));
            }
            if !chat_enabled {
                // Unticked catalog models are offered only for media/speech
                // capabilities; they stay out of chat/vision/search pickers.
                if restricted {
                    continue;
                }
                capabilities
                    .retain(|cap| crate::capabilities::MEDIA_CAPABILITIES.contains(&cap.as_str()));
                if capabilities.is_empty() {
                    continue;
                }
                input_types.clear();
            }
            let qualified = if is_virtual && model.contains('/') {
                model.clone()
            } else {
                format!("{}/{}", provider.id, model)
            };
            out.push(CapabilityModelView {
                value: qualified,
                provider_id: provider.id.clone(),
                provider_name: provider.name.clone(),
                model,
                input_types,
                capabilities,
                accent: provider.accent.clone(),
            });
        }
    }
    out
}

pub(super) async fn get_capabilities(State(state): State<AppState>) -> Json<Value> {
    let cfg = state.config_snapshot().await;
    let models = available_models(&state).await;
    Json(json!({
        "config": view(&cfg.capabilities),
        "models": models,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SearchApiUpdate {
    #[serde(default)]
    id: String,
    #[serde(default)]
    kind: SearchApiKind,
    #[serde(default)]
    name: String,
    #[serde(default)]
    base_url: String,
    #[serde(default = "default_true")]
    enabled: bool,
    /// `None` keeps the existing keys for this API id; `Some` replaces them.
    #[serde(default)]
    api_keys: Option<Vec<String>>,
    #[serde(default)]
    clear_api_keys: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SearchUpdate {
    prefer: agentx_config::SearchPreference,
    provider: SearchProviderChoice,
    native_models: agentx_config::NativeSearchMode,
    result_count: u8,
    web_content_limit: u32,
    apis: Vec<SearchApiUpdate>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CapabilitiesUpdate {
    vision: CapabilityTarget,
    image: CapabilityTarget,
    video: CapabilityTarget,
    speech_to_text: CapabilityTarget,
    text_to_speech: CapabilityTarget,
    image_resolution: String,
    image_timeout_secs: u64,
    search: SearchUpdate,
}

pub(super) async fn update_capabilities(
    State(state): State<AppState>,
    Json(input): Json<CapabilitiesUpdate>,
) -> Result<Json<Value>, ApiError> {
    let current = state.config_snapshot().await;
    let mut next = current.clone();

    let mut apis = Vec::with_capacity(input.search.apis.len());
    for api in input.search.apis {
        let existing = current
            .capabilities
            .search
            .apis
            .iter()
            .find(|item| item.id == api.id.trim());
        let id = if api.id.trim().is_empty() {
            format!("search-{}", &uuid::Uuid::new_v4().simple().to_string()[..8])
        } else {
            api.id.trim().to_string()
        };
        let name = api.name.trim().to_string();
        let name = if name.is_empty() {
            format!("{:?}", api.kind)
        } else {
            name
        };
        let keys = if api.clear_api_keys {
            Vec::new()
        } else if let Some(keys) = api.api_keys {
            normalize_api_keys(keys)
        } else {
            existing
                .map(|item| item.api_keys.clone())
                .unwrap_or_default()
        };
        apis.push(SearchApiConfig {
            id,
            kind: api.kind,
            name,
            api_keys: keys,
            base_url: api.base_url.trim().to_string(),
            enabled: api.enabled,
        });
    }

    next.capabilities = CapabilitiesConfig {
        vision: input.vision,
        image: input.image,
        video: input.video,
        speech_to_text: input.speech_to_text,
        text_to_speech: input.text_to_speech,
        image_resolution: input.image_resolution.trim().to_string(),
        image_timeout_secs: input.image_timeout_secs,
        search: agentx_config::SearchConfig {
            prefer: input.search.prefer,
            provider: input.search.provider,
            apis,
            native_models: input.search.native_models,
            result_count: input.search.result_count,
            web_content_limit: input.search.web_content_limit,
        },
    };
    next.capabilities
        .validate()
        .map_err(ApiError::bad_request)?;
    if next != current {
        state.persist_config(next.clone()).await?;
    }
    let models = available_models(&state).await;
    Ok(Json(json!({
        "config": view(&next.capabilities),
        "models": models,
    })))
}
