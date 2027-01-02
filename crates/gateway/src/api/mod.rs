//! Management API, gateway auth middleware, and shared helpers.

pub(crate) mod agents;
mod backup;
mod capabilities;
mod providers;
mod route_groups;
mod security_api;
mod sessions;
mod settings;
mod usage;

use std::collections::HashMap;
use std::sync::OnceLock;

use agentx_agents::AgentModel;
use agentx_config::ModelSettings;
use agentx_core::Protocol;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Json, Response};
use axum::routing::{get, patch, post};
use axum::Router;
use regex::Regex;
use serde_json::{json, Value};
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use tower_http::trace::TraceLayer;

use crate::AppState;

/// 32 MiB request body ceiling (large code prompts exceed axum's 2 MiB default).
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/api/health", get(health))
        .route(
            "/api/providers",
            get(providers::list_providers).post(providers::create_provider),
        )
        .route(
            "/api/providers/models",
            post(providers::fetch_provider_models),
        )
        .route("/api/providers/test", post(providers::test_provider_model))
        .route("/api/providers/detect", post(providers::detect_provider))
        .route("/api/providers/reorder", post(providers::reorder_providers))
        .route(
            "/api/providers/balances",
            get(providers::list_provider_balances),
        )
        .route(
            "/api/providers/{id}",
            get(providers::get_provider)
                .put(providers::update_provider)
                .delete(providers::delete_provider),
        )
        .route(
            "/api/providers/{id}/enabled",
            patch(providers::set_provider_enabled),
        )
        .route(
            "/api/providers/{id}/keys/{index}",
            get(providers::get_provider_key),
        )
        .route(
            "/api/providers/{id}/favicon",
            get(providers::get_provider_favicon),
        )
        .route(
            "/api/route-groups",
            get(route_groups::list_route_groups).post(route_groups::create_route_group),
        )
        .route(
            "/api/route-groups/{id}",
            axum::routing::put(route_groups::update_route_group)
                .delete(route_groups::delete_route_group),
        )
        .route("/api/agents", get(agents::list_agents))
        .route("/api/agents/{id}/connect", post(agents::connect_agent))
        .route("/api/agents/{id}/model", post(agents::set_agent_model))
        .route(
            "/api/agents/{id}/disconnect",
            post(agents::disconnect_agent),
        )
        .route(
            "/api/usage",
            get(usage::get_usage).delete(usage::clear_usage),
        )
        .route("/api/usage/requests", get(usage::list_usage_requests))
        .route(
            "/api/usage/requests/{id}",
            get(usage::get_usage_request_detail),
        )
        .route("/api/sessions", get(sessions::list_sessions))
        .route(
            "/api/sessions/{agent}/{id}",
            get(sessions::get_session_detail),
        )
        .route(
            "/api/settings",
            get(settings::get_settings).put(settings::update_settings),
        )
        .route(
            "/api/preferences",
            get(settings::get_preferences).put(settings::update_preferences),
        )
        .route(
            "/api/security",
            get(security_api::get_security).put(security_api::update_security),
        )
        .route(
            "/api/security/preview",
            post(security_api::preview_security),
        )
        .route(
            "/api/capabilities",
            get(capabilities::get_capabilities).put(capabilities::update_capabilities),
        )
        .route("/api/backup/export", post(backup::export_backup))
        .route("/api/backup/import", post(backup::import_backup));
    let api = crate::subscription::add_routes(api);
    let api = crate::provider_plugins_api::add_routes(api);

    let client = Router::new()
        .route("/v1/models", get(list_models))
        .route("/v1/chat/completions", post(crate::proxy::openai_chat))
        .route("/v1/responses", post(crate::proxy::openai_responses))
        .route("/v1/messages", post(crate::proxy::anthropic_messages))
        .route(
            "/v1/messages/count_tokens",
            post(crate::proxy::anthropic_count_tokens),
        )
        .route(
            "/v1beta/models/{*model_action}",
            post(crate::proxy::gemini_generate),
        )
        .route(
            "/v1/images/generations",
            post(crate::capabilities::media::openai_images),
        )
        .route("/v1/videos", post(crate::capabilities::media::create_video))
        .route(
            "/v1/videos/{id}",
            get(crate::capabilities::media::get_video),
        )
        .route(
            "/v1/videos/{id}/content",
            get(crate::capabilities::media::get_video_content),
        )
        .route(
            "/v1/audio/transcriptions",
            post(crate::capabilities::media::audio_transcriptions),
        )
        .route(
            "/v1/audio/speech",
            post(crate::capabilities::media::audio_speech),
        )
        .route(
            "/v1/media/{*name}",
            get(crate::capabilities::media::serve_media),
        )
        .route(
            "/v1/search",
            post(crate::capabilities::search::search_endpoint),
        )
        .route(
            "/firecrawl/v2/search",
            post(crate::capabilities::search::firecrawl_search),
        )
        .route(
            "/mcp/agentx/{kind}",
            post(crate::capabilities::mcp::handle_mcp),
        )
        .layer(middleware::from_fn_with_state(
            state.clone(),
            require_gateway_key,
        ));

    Router::new()
        .merge(api)
        .merge(client)
        .route(
            "/__plugin_bridge/{*rest}",
            post(crate::plugin_bridge::handle_bridge),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(desktop_cors())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Internal header populated by the auth middleware so usage records can
/// attribute requests made with a per-agent derived gateway key.
const CALLER_AGENT_HEADER: &str = "x-agentx-agent";

/// Requires the configured gateway API key on inference endpoints.
async fn require_gateway_key(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    if request.method() == Method::OPTIONS {
        return next.run(request).await;
    }

    let cfg = state.config_snapshot().await;
    let expected = cfg
        .gateway
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty());
    let Some(expected) = expected else {
        return next.run(request).await;
    };

    let presented = gateway_key_from_request(request.headers(), request.uri().query());
    let base_matches = presented
        .as_deref()
        .is_some_and(|token| keys_equal(token, expected));
    let caller_agent = if base_matches {
        None
    } else {
        presented
            .as_deref()
            .and_then(|token| agentx_agents::agent_for_api_key(expected, token))
    };
    if base_matches || caller_agent.is_some() {
        // Never trust a client-supplied value; only the middleware may set it.
        request
            .headers_mut()
            .remove(HeaderName::from_static(CALLER_AGENT_HEADER));
        if let Some(agent) = caller_agent {
            if let Ok(value) = HeaderValue::from_str(agent.name()) {
                request
                    .headers_mut()
                    .insert(HeaderName::from_static(CALLER_AGENT_HEADER), value);
            }
        }
        return next.run(request).await;
    }

    let inbound = protocol_for_path(request.uri().path());
    crate::upstream::proxy_error_response(
        inbound,
        StatusCode::UNAUTHORIZED,
        "invalid or missing gateway API key",
    )
}

fn gateway_key_from_request(headers: &HeaderMap, query: Option<&str>) -> Option<String> {
    if let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
    {
        if let Some((scheme, token)) = auth.trim().split_once(' ') {
            let token = token.trim();
            if scheme.eq_ignore_ascii_case("bearer") && !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }
    for name in ["x-api-key", "x-goog-api-key"] {
        if let Some(value) = headers.get(name).and_then(|value| value.to_str().ok()) {
            let token = value.trim();
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }
    if let Some(query) = query {
        for pair in query.split('&') {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            if name == "key" && !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn protocol_for_path(path: &str) -> Protocol {
    if path.starts_with("/v1/responses") {
        Protocol::Responses
    } else if path.starts_with("/v1/messages") {
        Protocol::Anthropic
    } else if path.starts_with("/v1beta") {
        Protocol::Gemini
    } else {
        Protocol::OpenAi
    }
}

fn keys_equal(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right) {
        diff |= a ^ b;
    }
    diff == 0
}

/// Only the AgentX desktop WebView (dev server or bundled Tauri origin) may call the local API.
fn desktop_cors() -> CorsLayer {
    let origins = [
        HeaderValue::from_static("http://127.0.0.1:1420"),
        HeaderValue::from_static("http://localhost:1420"),
        HeaderValue::from_static("http://tauri.localhost"),
        HeaderValue::from_static("https://tauri.localhost"),
        HeaderValue::from_static("tauri://localhost"),
    ];
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_methods(Any)
        .allow_headers(Any)
}

async fn health(State(state): State<AppState>) -> Json<Value> {
    let cfg = state.config_snapshot().await;
    let enabled = cfg.providers.iter().filter(|p| p.enabled).count();
    let runtime = state.runtime_snapshot().await;
    let (gateway_bind, gateway_port) = runtime
        .map(|r| (r.bind, r.port))
        .unwrap_or((cfg.gateway.bind.clone(), cfg.gateway.port));
    Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "uptimeSecs": state.inner.started_at.elapsed().as_secs(),
        "providers": { "total": cfg.providers.len(), "enabled": enabled },
        "gateway": { "bind": gateway_bind, "port": gateway_port }
    }))
}

async fn list_models(State(state): State<AppState>) -> Json<Value> {
    let cfg = state.config_snapshot().await;
    let names = enabled_models_with_plugins(&state, &cfg).await;
    let data: Vec<Value> = names
        .into_iter()
        .map(|id| json!({ "id": id, "object": "model", "created": 0, "owned_by": "agentx" }))
        .collect();
    Json(json!({ "object": "list", "data": data }))
}

/// 已启用供应商的模型与别名（`供应商ID/模型ID`）+ 已登录插件供应商的虚拟模型，
/// 供 `/v1/models` 与内置 Agent 接入写入模型目录共用。
async fn enabled_agent_models_with_plugins(
    state: &AppState,
    cfg: &agentx_config::AppConfig,
) -> Vec<AgentModel> {
    let plugin_providers = crate::plugin_bridge::virtual_providers_with_config(state, cfg).await;
    enabled_agent_models_with_plugin_providers(cfg, &plugin_providers)
}

fn enabled_agent_models_with_plugin_providers(
    cfg: &agentx_config::AppConfig,
    plugin_providers: &[agentx_config::ProviderConfig],
) -> Vec<AgentModel> {
    let mut out: Vec<AgentModel> = Vec::new();
    for provider in cfg.providers.iter().filter(|provider| provider.enabled) {
        for model in &provider.models {
            push_provider_model(&mut out, provider, model, false);
        }
        push_provider_aliases(&mut out, provider, false);
    }
    for provider in plugin_providers.iter().filter(|provider| provider.enabled) {
        for model in &provider.models {
            push_provider_model(&mut out, provider, model, true);
        }
        push_provider_aliases(&mut out, provider, true);
    }
    push_route_group_models(&mut out, cfg, plugin_providers);
    out
}

/// 把启用的路由组作为 `group/<id>` 虚拟模型加入目录；元数据取自首个可解析候选。
fn push_route_group_models(
    out: &mut Vec<AgentModel>,
    cfg: &agentx_config::AppConfig,
    plugin_providers: &[agentx_config::ProviderConfig],
) {
    for group in cfg.route_groups.iter().filter(|group| group.enabled) {
        let id = group.model_id();
        if out.iter().any(|model| model.id == id) {
            continue;
        }
        let mut resolved: Option<(String, Option<ModelSettings>)> = None;
        for candidate in &group.candidates {
            let Some((provider_id, model_name)) = candidate.trim().split_once('/') else {
                continue;
            };
            let Some(provider) = cfg
                .providers
                .iter()
                .chain(plugin_providers.iter())
                .find(|provider| provider.enabled && provider.id == provider_id)
            else {
                continue;
            };
            let mapped = provider
                .model_map
                .get(model_name)
                .map(String::as_str)
                .unwrap_or(model_name);
            let settings = provider
                .model_settings
                .get(model_name)
                .or_else(|| provider.model_settings.get(mapped))
                .or_else(|| {
                    provider
                        .model_settings
                        .get(&format!("{provider_id}/{model_name}"))
                })
                .cloned();
            resolved = Some((mapped.to_string(), settings));
            break;
        }
        let Some((inference_id, settings)) = resolved else {
            continue;
        };
        out.push(build_agent_model(id, &inference_id, settings.as_ref()));
    }
}

fn push_provider_aliases(
    out: &mut Vec<AgentModel>,
    provider: &agentx_config::ProviderConfig,
    qualified: bool,
) {
    let mut aliases: Vec<&String> = provider.model_map.keys().collect();
    aliases.sort();
    for alias in aliases {
        push_provider_model(out, provider, alias, qualified);
    }
}

/// 已启用模型的 ID 列表（`/v1/models` 与旧版 Agent 接入使用）。
async fn enabled_models_with_plugins(
    state: &AppState,
    cfg: &agentx_config::AppConfig,
) -> Vec<String> {
    enabled_agent_models_with_plugins(state, cfg)
        .await
        .into_iter()
        .map(|model| model.id)
        .collect()
}

fn push_provider_model(
    out: &mut Vec<AgentModel>,
    provider: &agentx_config::ProviderConfig,
    name: &str,
    qualified: bool,
) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    let id = if qualified {
        name.to_string()
    } else {
        format!("{}/{}", provider.id, name)
    };
    if out.iter().any(|model| model.id == id) {
        return;
    }
    let mapped = provider
        .model_map
        .get(name)
        .map(String::as_str)
        .unwrap_or(name);
    let settings = provider
        .model_settings
        .get(name)
        .or_else(|| provider.model_settings.get(mapped))
        .or_else(|| provider.model_settings.get(&id));
    out.push(build_agent_model(id, mapped, settings));
}

fn reasoning_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(r"(?i)(deepseek-v4|deepseek-r|gpt-5|gpt-6|(^|[^a-z0-9])o[134]([^0-9]|$)|claude-(3[.-]?7|4|5)|claude-(opus|sonnet|haiku|fable)|gemini|kimi-k[23]|glm-5|grok-4|qwen3|qwq|minimax-m|step-[3-5])").expect("valid reasoning regex")
    })
}

fn vision_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(r"(?i)(deepseek-v4|gpt-4o|gpt-4\.1|gpt-5|gpt-6|claude-(3|4|5)|claude-(opus|sonnet|haiku|fable)|gemini|glm-4\.?6v|glm-5|qwen[34].*vl|qwen[34]|kimi.*vl|kimi-k3|grok.*vision)").expect("valid vision regex")
    })
}

fn infer_model_defaults(model_id: &str) -> (Vec<String>, Vec<String>) {
    let id = model_id.to_lowercase();
    let reasoning = reasoning_pattern().is_match(&id);
    let vision = vision_pattern().is_match(&id);
    let input_types = if vision {
        vec!["text".to_string(), "image".to_string()]
    } else {
        vec!["text".to_string()]
    };
    let capabilities = if reasoning {
        vec!["tools".to_string(), "reasoning".to_string()]
    } else {
        vec!["tools".to_string()]
    };
    (input_types, capabilities)
}

fn build_agent_model(
    id: String,
    inference_id: &str,
    settings: Option<&ModelSettings>,
) -> AgentModel {
    let settings = settings.cloned().unwrap_or_default().normalized();
    let (inferred_inputs, inferred_caps) = infer_model_defaults(inference_id);
    let input_types = if settings.input_types.is_empty() {
        inferred_inputs
    } else {
        settings.input_types
    };
    let capabilities = if settings.capabilities.is_empty() {
        inferred_caps
    } else {
        settings.capabilities
    };
    let reasoning_efforts = if !settings.reasoning_efforts.is_empty() {
        settings.reasoning_efforts
    } else if capabilities.iter().any(|item| item == "reasoning") {
        vec![
            "low".to_string(),
            "medium".to_string(),
            "high".to_string(),
            "max".to_string(),
        ]
    } else {
        Vec::new()
    };
    AgentModel {
        id,
        context_window: settings.context_window,
        max_output: settings.max_output,
        input_types,
        capabilities,
        reasoning_efforts,
    }
}

fn clean_list(items: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let trimmed = item.trim();
        if !trimmed.is_empty() && !out.iter().any(|s| s == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn clean_map(map: HashMap<String, String>) -> HashMap<String, String> {
    map.into_iter()
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .filter(|(k, v)| !k.is_empty() && !v.is_empty())
        .collect()
}

fn clean_model_settings(
    settings: HashMap<String, ModelSettings>,
) -> HashMap<String, ModelSettings> {
    settings
        .into_iter()
        .filter(|(model_id, _)| !model_id.trim().is_empty())
        .map(|(model_id, value)| (model_id.trim().to_string(), value.normalized()))
        .collect()
}

fn clean_headers(headers: HashMap<String, String>) -> HashMap<String, String> {
    headers
        .into_iter()
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .filter(|(k, _)| !k.is_empty())
        .collect()
}

fn clean_extra_body(extra: HashMap<String, Value>) -> HashMap<String, Value> {
    let mut out = HashMap::new();
    for (raw_key, value) in extra {
        let key = match raw_key.strip_prefix('!') {
            Some(rest) => {
                let rest = rest.trim();
                if rest.is_empty() {
                    continue;
                }
                format!("!{rest}")
            }
            None => {
                let trimmed = raw_key.trim();
                if trimmed.is_empty() {
                    continue;
                }
                trimmed.to_string()
            }
        };
        out.insert(key, value);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentx_config::{AppConfig, ProviderConfig};
    use serde_json::json;

    fn provider_from_json(value: Value) -> ProviderConfig {
        serde_json::from_value(value).expect("provider config")
    }

    #[test]
    fn enabled_models_merges_logged_in_plugin_models() {
        let cfg: AppConfig = serde_json::from_value(json!({
            "providers": [
                {
                    "id": "plain",
                    "name": "Plain",
                    "protocol": "openai",
                    "baseUrl": "https://example.test/v1",
                    "enabled": true,
                    "models": ["plain-model"],
                    "modelMap": { "plain-alias": "plain-model" },
                    "modelSettings": {
                        "plain-model": {
                            "contextWindow": 922000,
                            "maxOutput": 128000,
                            "inputTypes": ["text", "image"],
                            "capabilities": ["tools", "reasoning"],
                            "reasoningEfforts": []
                        }
                    }
                },
                {
                    "id": "disabled",
                    "name": "Disabled",
                    "protocol": "openai",
                    "baseUrl": "https://example.test/v1",
                    "enabled": false,
                    "models": ["disabled-model"]
                }
            ]
        }))
        .expect("app config");
        let plugins = vec![
            provider_from_json(json!({
                "id": "plugin-mock-chat",
                "name": "Mock · Chat",
                "protocol": "openai",
                "baseUrl": "http://127.0.0.1:3426/__plugin_bridge/token/mock/chat/v1",
                "enabled": true,
                "models": ["mock/mock-chat"],
                "modelMap": { "mock/mock-chat": "mock-chat" }
            })),
            provider_from_json(json!({
                "id": "plugin-off-chat",
                "name": "Off · Chat",
                "protocol": "openai",
                "baseUrl": "http://127.0.0.1:3426/__plugin_bridge/token/off/chat/v1",
                "enabled": false,
                "models": ["off/off-chat"]
            })),
        ];
        let merged = enabled_agent_models_with_plugin_providers(&cfg, &plugins);
        let ids: Vec<&str> = merged.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["plain/plain-model", "plain/plain-alias", "mock/mock-chat"]
        );

        let plain = &merged[0];
        assert_eq!(plain.context_window, Some(922000));
        assert_eq!(plain.max_output, Some(128000));
        assert_eq!(plain.input_types, vec!["text", "image"]);
        assert_eq!(plain.capabilities, vec!["tools", "reasoning"]);
        assert_eq!(
            plain.reasoning_efforts,
            vec!["low", "medium", "high", "max"]
        );

        // 别名解析到目标模型的配置与推导结果
        let alias = &merged[1];
        assert_eq!(alias.context_window, Some(922000));
        assert_eq!(
            alias.reasoning_efforts,
            vec!["low", "medium", "high", "max"]
        );

        // 未配置模型设置时按模型名推导
        let plugin = &merged[2];
        assert_eq!(plugin.context_window, None);
        assert_eq!(plugin.input_types, vec!["text"]);
        assert_eq!(plugin.capabilities, vec!["tools"]);
        assert!(plugin.reasoning_efforts.is_empty());
    }
}
