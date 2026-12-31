use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path as FsPath;

use antx_agents::{AgentContext, AgentInfo};
use antx_auth::SubscriptionKind;
use antx_config::{
    is_valid_provider_id, normalize_api_keys, AppConfig, AuthMode, CloseBehavior, ModelSettings,
    PreferencesConfig, ProviderConfig, ProxyMode, PublicProvider, ReduceMotionMode, SecurityConfig,
};
use antx_core::ir::unique_models;
use antx_core::{ClientIdentity, Protocol};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, patch, post};
use axum::Router;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use tower_http::trace::TraceLayer;

use crate::error::ApiError;
use crate::{now_ms, probe, proxy, subscription, AppState};

/// 32 MiB request body ceiling (large code prompts exceed axum's 2 MiB default).
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/api/health", get(health))
        .route("/api/providers", get(list_providers).post(create_provider))
        .route("/api/providers/models", post(fetch_provider_models))
        .route("/api/providers/test", post(test_provider_model))
        .route("/api/providers/detect", post(detect_provider))
        .route(
            "/api/providers/{id}",
            get(get_provider)
                .put(update_provider)
                .delete(delete_provider),
        )
        .route("/api/providers/{id}/enabled", patch(set_provider_enabled))
        .route("/api/providers/{id}/favicon", get(get_provider_favicon))
        .route("/api/agents", get(list_agents))
        .route("/api/agents/{id}/connect", post(connect_agent))
        .route("/api/agents/{id}/model", post(set_agent_model))
        .route("/api/agents/{id}/disconnect", post(disconnect_agent))
        .route("/api/usage", get(get_usage).delete(clear_usage))
        .route("/api/usage/requests", get(list_usage_requests))
        .route("/api/sessions", get(list_sessions))
        .route("/api/sessions/{agent}/{id}", get(get_session_detail))
        .route("/api/settings", get(get_settings).put(update_settings))
        .route(
            "/api/preferences",
            get(get_preferences).put(update_preferences),
        )
        .route("/api/security", get(get_security).put(update_security))
        .route("/api/security/preview", post(preview_security))
        .route("/api/backup/export", post(export_backup))
        .route("/api/backup/import", post(import_backup));
    let api = subscription::add_routes(api);
    let api = crate::plugins_api::add_routes(api);
    let api = crate::provider_plugins_api::add_routes(api);

    let client = Router::new()
        .route("/v1/models", get(list_models))
        .route("/v1/chat/completions", post(proxy::openai_chat))
        .route("/v1/responses", post(proxy::openai_responses))
        .route("/v1/messages", post(proxy::anthropic_messages))
        .route(
            "/v1/messages/count_tokens",
            post(proxy::anthropic_count_tokens),
        )
        .route(
            "/v1beta/models/{*model_action}",
            post(proxy::gemini_generate),
        )
        .layer(middleware::from_fn_with_state(
            state.clone(),
            require_gateway_key,
        ));

    Router::new()
        .merge(api)
        .merge(client)
        .route("/__plugin_bridge/{*rest}", post(crate::plugin_bridge::handle_bridge))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(desktop_cors())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Requires the configured gateway API key on inference endpoints.
async fn require_gateway_key(
    State(state): State<AppState>,
    request: Request,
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
    if presented
        .as_deref()
        .is_some_and(|token| keys_equal(token, expected))
    {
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

/// Only the AntX desktop WebView (dev server or bundled Tauri origin) may call the local API.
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

async fn list_providers(State(state): State<AppState>) -> Json<Vec<PublicProvider>> {
    let cfg = state.config_snapshot().await;
    Json(
        cfg.providers
            .iter()
            .map(ProviderConfig::to_public)
            .collect(),
    )
}

async fn get_provider(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PublicProvider>, ApiError> {
    let cfg = state.config_snapshot().await;
    cfg.providers
        .iter()
        .find(|p| p.id == id)
        .map(ProviderConfig::to_public)
        .map(Json)
        .ok_or_else(|| ApiError::not_found("未找到供应商"))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInput {
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub protocol: Protocol,
    pub base_url: String,
    #[serde(default)]
    pub base_urls: HashMap<String, String>,
    #[serde(default)]
    pub auth_mode: AuthMode,
    #[serde(default)]
    pub subscription_kind: Option<SubscriptionKind>,
    /// Legacy single-key field still accepted by older clients.
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub api_keys: Vec<String>,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub model_map: HashMap<String, String>,
    #[serde(default)]
    pub model_settings: HashMap<String, ModelSettings>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub accent: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub extra_body: HashMap<String, Value>,
    #[serde(default)]
    pub client_identity: ClientIdentity,
}

fn default_enabled() -> bool {
    true
}

async fn create_provider(
    State(state): State<AppState>,
    Json(input): Json<ProviderInput>,
) -> Result<Response, ApiError> {
    let mut cfg = state.config_snapshot().await;
    let requested_id = input
        .id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if let Some(raw) = requested_id {
        if !is_valid_provider_id(raw) {
            return Err(ApiError::bad_request(
                "供应商 ID 仅支持小写字母、数字、点、下划线和连字符",
            ));
        }
    }
    let id = match requested_id {
        Some(raw) => raw.to_string(),
        None => derive_provider_id(&input.name, &cfg.providers),
    };

    if cfg.providers.iter().any(|p| p.id == id) {
        return Err(ApiError::conflict(format!("供应商 ID「{id}」已存在")));
    }

    let mut keys = input.api_keys;
    if let Some(legacy) = input.api_key {
        keys.insert(0, legacy);
    }
    let base_url = input.base_url.trim().to_string();
    let mut base_urls = clean_map(input.base_urls);
    base_urls.insert(input.protocol.as_str().to_string(), base_url.clone());
    let provider = ProviderConfig {
        id,
        name: input.name.trim().to_string(),
        protocol: input.protocol,
        base_url,
        base_urls,
        auth_mode: input.auth_mode,
        subscription_kind: input.subscription_kind,
        api_keys: normalize_api_keys(keys),
        accounts: Vec::new(),
        models: clean_list(input.models),
        model_map: clean_map(input.model_map),
        model_settings: clean_model_settings(input.model_settings),
        enabled: input.enabled,
        accent: input.accent.unwrap_or_else(|| "#6E73F7".into()),
        headers: clean_headers(input.headers),
        extra_body: clean_extra_body(input.extra_body),
        client_identity: input.client_identity,
    };

    let public = provider.to_public();
    cfg.providers.push(provider);
    state.persist_config(cfg).await?;
    Ok((StatusCode::CREATED, Json(public)).into_response())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUpdate {
    pub id: Option<String>,
    pub name: Option<String>,
    pub protocol: Option<Protocol>,
    pub base_url: Option<String>,
    pub base_urls: Option<HashMap<String, String>>,
    pub auth_mode: Option<AuthMode>,
    pub subscription_kind: Option<SubscriptionKind>,
    /// Legacy single-key field: a non-empty string is appended to the pool.
    pub api_key: Option<String>,
    /// Keys appended to the pool (duplicates ignored).
    pub add_api_keys: Option<Vec<String>>,
    /// Zero-based indexes removed from the existing pool before additions.
    pub remove_api_keys: Option<Vec<usize>>,
    pub models: Option<Vec<String>>,
    pub model_map: Option<HashMap<String, String>>,
    pub model_settings: Option<HashMap<String, ModelSettings>>,
    pub enabled: Option<bool>,
    pub accent: Option<String>,
    pub headers: Option<HashMap<String, String>>,
    pub extra_body: Option<HashMap<String, Value>>,
    pub client_identity: Option<ClientIdentity>,
}

async fn update_provider(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<ProviderUpdate>,
) -> Result<Json<PublicProvider>, ApiError> {
    let mut cfg = state.config_snapshot().await;
    let index = cfg
        .providers
        .iter()
        .position(|p| p.id == id)
        .ok_or_else(|| ApiError::not_found("未找到供应商"))?;
    if let Some(raw) = input.id.as_deref() {
        let next = raw.trim();
        if !is_valid_provider_id(next) {
            return Err(ApiError::bad_request(
                "供应商 ID 仅支持小写字母、数字、点、下划线和连字符",
            ));
        }
        if next != cfg.providers[index].id {
            if cfg
                .providers
                .iter()
                .enumerate()
                .any(|(i, p)| i != index && p.id == next)
            {
                return Err(ApiError::conflict(format!("供应商 ID「{next}」已存在")));
            }
            cfg.providers[index].id = next.to_string();
        }
    }
    let provider = &mut cfg.providers[index];

    if let Some(name) = input.name {
        provider.name = name.trim().to_string();
    }
    if let Some(base_urls) = input.base_urls {
        provider.base_urls = clean_map(base_urls);
    }
    if let Some(protocol) = input.protocol {
        provider.protocol = protocol;
    }
    if let Some(base_url) = input.base_url {
        provider.base_url = base_url.trim().to_string();
    }
    if !provider.base_url.trim().is_empty() {
        provider
            .base_urls
            .insert(provider.protocol.as_str().to_string(), provider.base_url.clone());
    }
    if let Some(mode) = input.auth_mode {
        provider.auth_mode = mode;
    }
    if let Some(kind) = input.subscription_kind {
        if !provider.accounts.is_empty() && provider.subscription_kind != Some(kind) {
            return Err(ApiError::conflict("已绑定订阅账号，无法切换订阅类型"));
        }
        provider.subscription_kind = Some(kind);
    }
    if let Some(remove) = input.remove_api_keys {
        let mut indexes: Vec<usize> = remove
            .into_iter()
            .filter(|&index| index < provider.api_keys.len())
            .collect();
        indexes.sort_unstable();
        indexes.dedup();
        for index in indexes.into_iter().rev() {
            provider.api_keys.remove(index);
        }
    }
    let mut additions = input.add_api_keys.unwrap_or_default();
    if let Some(legacy) = input.api_key {
        additions.push(legacy);
    }
    for key in normalize_api_keys(additions) {
        if !provider.api_keys.contains(&key) {
            provider.api_keys.push(key);
        }
    }
    if let Some(models) = input.models {
        provider.models = clean_list(models);
    }
    if let Some(map) = input.model_map {
        provider.model_map = clean_map(map);
    }
    if let Some(settings) = input.model_settings {
        provider.model_settings = clean_model_settings(settings);
    }
    if let Some(enabled) = input.enabled {
        provider.enabled = enabled;
    }
    if let Some(accent) = input.accent {
        provider.accent = accent;
    }
    if let Some(headers) = input.headers {
        provider.headers = clean_headers(headers);
    }
    if let Some(extra_body) = input.extra_body {
        provider.extra_body = clean_extra_body(extra_body);
    }
    if let Some(client_identity) = input.client_identity {
        provider.client_identity = client_identity;
    }

    let public = provider.to_public();
    state.persist_config(cfg).await?;
    if public.id != id {
        state.inner.favicons.remove(&id).await;
    }
    Ok(Json(public))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EnabledPatch {
    enabled: bool,
}

async fn set_provider_enabled(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(patch): Json<EnabledPatch>,
) -> Result<Json<PublicProvider>, ApiError> {
    let mut cfg = state.config_snapshot().await;
    let Some(provider) = cfg.providers.iter_mut().find(|p| p.id == id) else {
        return Err(ApiError::not_found("未找到供应商"));
    };
    provider.enabled = patch.enabled;
    let public = provider.to_public();
    state.persist_config(cfg).await?;
    Ok(Json(public))
}

#[derive(Debug, Deserialize)]
struct FaviconQuery {
    refresh: Option<String>,
}

/// Returns a provider's website icon, discovering and caching it on first use.
async fn get_provider_favicon(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<FaviconQuery>,
) -> Response {
    let provider = {
        let cfg = state.config_snapshot().await;
        cfg.providers.into_iter().find(|provider| provider.id == id)
    };
    let Some(provider) = provider else {
        return ApiError::not_found("未找到供应商").into_response();
    };
    let refresh = query
        .refresh
        .as_deref()
        .is_some_and(|value| matches!(value, "1" | "true" | "yes"));
    match state
        .inner
        .favicons
        .get(&state.inner.http, &provider, refresh)
        .await
    {
        Ok(icon) => {
            let mut headers = HeaderMap::new();
            if let Ok(value) = HeaderValue::from_str(&icon.content_type) {
                headers.insert(header::CONTENT_TYPE, value);
            }
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=3600"),
            );
            headers.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
            headers.insert(
                "content-security-policy",
                HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'"),
            );
            (headers, icon.bytes.as_ref().clone()).into_response()
        }
        Err(err) => {
            tracing::debug!(provider = %provider.id, error = %err, "供应商网站图标获取失败");
            ApiError::not_found("未获取到供应商网站图标").into_response()
        }
    }
}

async fn delete_provider(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let mut cfg = state.config_snapshot().await;
    let removed = cfg.providers.iter().find(|p| p.id == id).cloned();
    let Some(removed) = removed else {
        return Err(ApiError::not_found("未找到供应商"));
    };
    cfg.providers.retain(|p| p.id != id);
    state.persist_config(cfg).await?;
    subscription::remove_provider_credentials(&state, &removed);
    state.inner.favicons.remove(&removed.id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UsageQuery {
    range: Option<String>,
    tz_offset_minutes: Option<i32>,
}

async fn get_usage(
    State(state): State<AppState>,
    Query(query): Query<UsageQuery>,
) -> Result<Json<Value>, ApiError> {
    let range = antx_usage::UsageRange::parse(query.range.as_deref());
    let tz_offset_minutes = query.tz_offset_minutes.unwrap_or(0);
    let summary = state
        .inner
        .usage_store
        .report(range, now_ms(), tz_offset_minutes)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    serde_json::to_value(summary)
        .map(Json)
        .map_err(|e| ApiError::internal(e.to_string()))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UsageRequestsQuery {
    range: Option<String>,
    tz_offset_minutes: Option<i32>,
    limit: Option<usize>,
    offset: Option<usize>,
}

async fn list_usage_requests(
    State(state): State<AppState>,
    Query(query): Query<UsageRequestsQuery>,
) -> Result<Json<Value>, ApiError> {
    let range = antx_usage::UsageRange::parse(query.range.as_deref());
    let tz_offset_minutes = query.tz_offset_minutes.unwrap_or(0);
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let offset = query.offset.unwrap_or(0);
    let page = state
        .inner
        .usage_store
        .requests(range, now_ms(), tz_offset_minutes, limit, offset)
        .await
        .map_err(|e| ApiError::internal(format!("读取请求记录失败：{e}")))?;
    serde_json::to_value(page)
        .map(Json)
        .map_err(|e| ApiError::internal(e.to_string()))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentModelRequest {
    model: String,
}

async fn list_sessions(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let disabled = state
        .config_snapshot()
        .await
        .preferences
        .disabled_session_sources;
    let payload =
        tokio::task::spawn_blocking(move || antx_sessions::list_sessions(now_ms(), &disabled))
            .await
            .map_err(|e| ApiError::internal(format!("读取本机会话失败：{e}")))?;
    serde_json::to_value(payload)
        .map(Json)
        .map_err(|e| ApiError::internal(e.to_string()))
}

async fn get_session_detail(
    State(state): State<AppState>,
    Path((agent, id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    if state
        .config_snapshot()
        .await
        .preferences
        .disabled_session_sources
        .iter()
        .any(|source| source == &agent)
    {
        return Err(ApiError::not_found("未找到会话"));
    }
    let detail = tokio::task::spawn_blocking(move || antx_sessions::session_detail(&agent, &id))
        .await
        .map_err(|e| ApiError::internal(format!("读取会话详情失败：{e}")))?;
    let Some(detail) = detail else {
        return Err(ApiError::not_found("未找到会话"));
    };
    serde_json::to_value(detail)
        .map(Json)
        .map_err(|e| ApiError::internal(e.to_string()))
}

async fn clear_usage(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    state
        .inner
        .usage_store
        .clear()
        .await
        .map_err(|e| ApiError::internal(format!("清空用量记录失败：{e}")))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn agent_context(state: &AppState, cfg: &antx_config::AppConfig) -> AgentContext {
    let runtime = state.runtime_snapshot().await;
    let (bind, port) = runtime
        .map(|item| (item.bind, item.port))
        .unwrap_or_else(|| (cfg.gateway.bind.clone(), cfg.gateway.port));
    let host = match bind.as_str() {
        "" | "0.0.0.0" => "127.0.0.1".to_string(),
        "::" => "::1".to_string(),
        other => other.to_string(),
    };
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host
    };
    let gateway_base_url = format!("http://{host}:{port}");
    let backup_dir = state
        .inner
        .config_store
        .path()
        .parent()
        .map(|parent| parent.join("agent-backups"))
        .unwrap_or_else(|| std::path::PathBuf::from("agent-backups"));
    let api_key = cfg.gateway.api_key.clone().unwrap_or_default();
    if state.inner.agent_env_overrides {
        AgentContext::with_env_overrides(
            &state.inner.agent_home,
            backup_dir,
            gateway_base_url,
            api_key,
        )
    } else {
        AgentContext::new(
            &state.inner.agent_home,
            backup_dir,
            gateway_base_url,
            api_key,
        )
    }
}

async fn list_agents(State(state): State<AppState>) -> Json<Vec<AgentInfo>> {
    let cfg = state.config_snapshot().await;
    let ctx = agent_context(&state, &cfg).await;
    Json(antx_agents::list_agents(&ctx))
}

async fn connect_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<AgentModelRequest>,
) -> Result<Json<AgentInfo>, ApiError> {
    let cfg = state.config_snapshot().await;
    let ctx = agent_context(&state, &cfg).await;
    let models = enabled_models_with_plugins(&state, &cfg).await;
    Ok(Json(antx_agents::connect_agent_with_models(
        &ctx,
        &id,
        &input.model,
        &models,
    )?))
}

async fn set_agent_model(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<AgentModelRequest>,
) -> Result<Json<AgentInfo>, ApiError> {
    let cfg = state.config_snapshot().await;
    let ctx = agent_context(&state, &cfg).await;
    let models = enabled_models_with_plugins(&state, &cfg).await;
    Ok(Json(antx_agents::connect_agent_with_models(
        &ctx,
        &id,
        &input.model,
        &models,
    )?))
}

async fn disconnect_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AgentInfo>, ApiError> {
    let cfg = state.config_snapshot().await;
    let ctx = agent_context(&state, &cfg).await;
    Ok(Json(antx_agents::disconnect_agent(&ctx, &id)?))
}

async fn get_settings(State(state): State<AppState>) -> Json<Value> {
    let cfg = state.config_snapshot().await;
    settings_json(&state, &cfg).await
}

async fn get_preferences(State(state): State<AppState>) -> Json<PreferencesConfig> {
    Json(state.config_snapshot().await.preferences)
}

async fn get_security(State(state): State<AppState>) -> Json<SecurityConfig> {
    Json(state.config_snapshot().await.security)
}

async fn update_security(
    State(state): State<AppState>,
    Json(mut input): Json<SecurityConfig>,
) -> Result<Json<SecurityConfig>, ApiError> {
    input.custom_words = input
        .custom_words
        .into_iter()
        .map(|word| word.trim().to_string())
        .filter(|word| !word.is_empty())
        .collect();
    input.custom_rules = input
        .custom_rules
        .into_iter()
        .filter(|rule| !rule.kind.trim().is_empty() || !rule.prefix.trim().is_empty() || !rule.regex.trim().is_empty())
        .map(|mut rule| {
            rule.kind = rule.kind.trim().to_string();
            rule.prefix = rule.prefix.trim().to_string();
            rule.regex = rule.regex.trim().to_string();
            rule
        })
        .collect();
    input.allowlist = input
        .allowlist
        .into_iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect();
    input.skipped_providers = input
        .skipped_providers
        .into_iter()
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .collect();
    crate::security::validate_security_config(&input).map_err(ApiError::bad_request)?;
    let current = state.config_snapshot().await;
    if current.security != input {
        let mut next = current.clone();
        next.security = input.clone();
        state.persist_config(next).await?;
    }
    Ok(Json(input))
}

#[derive(Debug, Deserialize)]
struct SecurityPreviewInput {
    text: String,
    #[serde(default)]
    config: Option<SecurityConfig>,
}

async fn preview_security(
    State(state): State<AppState>,
    Json(input): Json<SecurityPreviewInput>,
) -> Result<Json<Value>, ApiError> {
    if input.text.chars().count() > 200_000 {
        return Err(ApiError::bad_request("预览文本不能超过 20 万字"));
    }
    let config = match input.config {
        Some(config) => {
            crate::security::validate_security_config(&config).map_err(ApiError::bad_request)?;
            config
        }
        None => state.config_snapshot().await.security,
    };
    let (output, record) = state.inner.security.preview(&config, &input.text);
    Ok(Json(json!({
        "output": output,
        "masked": record.masked,
        "warned": record.warned,
        "blocked": record.blocked,
        "hits": record.hits,
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreferencesUpdate {
    close_behavior: Option<CloseBehavior>,
    start_minimized: Option<bool>,
    toast_duration_ms: Option<u32>,
    sticky_error_toasts: Option<bool>,
    disabled_session_sources: Option<Vec<String>>,
    ui_scale: Option<u32>,
    reduce_motion: Option<ReduceMotionMode>,
    proxy_mode: Option<ProxyMode>,
    proxy_url: Option<String>,
}

const SESSION_SOURCES: [&str; 4] = ["codex", "claude-code", "qoder", "qoder-cn"];

fn valid_proxy_url(raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h") && url.host_str().is_some()
}

async fn update_preferences(
    State(state): State<AppState>,
    Json(input): Json<PreferencesUpdate>,
) -> Result<Json<PreferencesConfig>, ApiError> {
    let current = state.config_snapshot().await;
    let mut next = current.clone();

    if let Some(behavior) = input.close_behavior {
        next.preferences.close_behavior = behavior;
    }
    if let Some(start_minimized) = input.start_minimized {
        next.preferences.start_minimized = start_minimized;
    }
    if let Some(duration) = input.toast_duration_ms {
        if !(1500..=15000).contains(&duration) {
            return Err(ApiError::bad_request("提示停留时长需为 1500–15000 毫秒"));
        }
        next.preferences.toast_duration_ms = duration;
    }
    if let Some(sticky) = input.sticky_error_toasts {
        next.preferences.sticky_error_toasts = sticky;
    }
    if let Some(sources) = input.disabled_session_sources {
        let mut cleaned: Vec<String> = Vec::new();
        for raw in sources {
            let id = raw.trim();
            if SESSION_SOURCES.contains(&id) && !cleaned.iter().any(|item| item == id) {
                cleaned.push(id.to_string());
            }
        }
        next.preferences.disabled_session_sources = cleaned;
    }
    if let Some(scale) = input.ui_scale {
        if !matches!(scale, 90 | 100 | 110 | 125) {
            return Err(ApiError::bad_request("界面缩放仅支持 90/100/110/125"));
        }
        next.preferences.ui_scale = scale;
    }
    if let Some(reduce_motion) = input.reduce_motion {
        next.preferences.reduce_motion = reduce_motion;
    }
    if let Some(proxy_url) = input.proxy_url {
        let trimmed = proxy_url.trim();
        if trimmed.len() > 2048 || trimmed.chars().any(char::is_control) {
            return Err(ApiError::bad_request("代理地址格式无效"));
        }
        next.preferences.proxy_url = trimmed.to_string();
    }
    if let Some(proxy_mode) = input.proxy_mode {
        next.preferences.proxy_mode = proxy_mode;
    }
    let proxy_url = next.preferences.proxy_url.trim();
    if next.preferences.proxy_mode == ProxyMode::Manual && proxy_url.is_empty() {
        return Err(ApiError::bad_request("代理地址不能为空"));
    }
    if !proxy_url.is_empty() && !valid_proxy_url(proxy_url) {
        return Err(ApiError::bad_request(
            "仅支持 http、https、socks5、socks5h 地址",
        ));
    }

    if next != current {
        state.persist_config(next.clone()).await?;
    }
    Ok(Json(next.preferences))
}

const BACKUP_FORMAT: &str = "antx-backup";
const BACKUP_VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupCredentials {
    vault: String,
    key: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupFile {
    format: String,
    version: u32,
    exported_at_ms: i64,
    config: AppConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    credentials: Option<BackupCredentials>,
}

async fn read_optional_file(path: &FsPath) -> Result<Option<Vec<u8>>, ApiError> {
    match tokio::fs::read(path).await {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(ApiError::internal(format!(
            "读取文件失败（{}）：{err}",
            path.display()
        ))),
    }
}

async fn export_backup(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let config = state.config_snapshot().await;
    let config_dir = state
        .inner
        .config_store
        .path()
        .parent()
        .unwrap_or_else(|| FsPath::new("."))
        .to_path_buf();
    let vault = read_optional_file(&config_dir.join("credentials.enc")).await?;
    let key = read_optional_file(&config_dir.join("credentials.key")).await?;
    let credentials = match (vault, key) {
        (Some(vault), Some(key)) => Some(BackupCredentials {
            vault: B64.encode(vault),
            key: B64.encode(key),
        }),
        _ => None,
    };
    let data_dir = state
        .inner
        .usage_store
        .path()
        .parent()
        .unwrap_or_else(|| FsPath::new("."))
        .to_path_buf();
    let backup_dir = data_dir.join("backups");
    tokio::fs::create_dir_all(&backup_dir)
        .await
        .map_err(|err| ApiError::internal(format!("创建备份目录失败：{err}")))?;
    let timestamp = now_ms();
    let file_name = format!("antx-backup-{timestamp}.json");
    let path = backup_dir.join(&file_name);
    let backup = BackupFile {
        format: BACKUP_FORMAT.to_string(),
        version: BACKUP_VERSION,
        exported_at_ms: timestamp,
        config,
        credentials,
    };
    let includes_credentials = backup.credentials.is_some();
    let json = serde_json::to_string_pretty(&backup)
        .map_err(|err| ApiError::internal(format!("生成配置备份失败：{err}")))?;
    tokio::fs::write(&path, format!("{json}\n"))
        .await
        .map_err(|err| ApiError::internal(format!("写入配置备份失败：{err}")))?;
    Ok(Json(json!({
        "fileName": file_name,
        "path": path.to_string_lossy(),
        "includesCredentials": includes_credentials,
    })))
}

async fn import_backup(
    State(state): State<AppState>,
    Json(backup): Json<BackupFile>,
) -> Result<Json<Value>, ApiError> {
    if backup.format != BACKUP_FORMAT {
        return Err(ApiError::bad_request("备份文件格式不受支持"));
    }
    if backup.version != BACKUP_VERSION {
        return Err(ApiError::bad_request("备份文件版本不受支持"));
    }
    backup
        .config
        .validate()
        .map_err(|err| ApiError::bad_request(format!("备份配置无效：{err}")))?;

    let decoded_credentials = match &backup.credentials {
        Some(credentials) => {
            let vault = B64
                .decode(credentials.vault.trim())
                .map_err(|_| ApiError::bad_request("备份中的凭据数据无效"))?;
            let key = B64
                .decode(credentials.key.trim())
                .map_err(|_| ApiError::bad_request("备份中的凭据数据无效"))?;
            if key.len() != 32 || vault.is_empty() {
                return Err(ApiError::bad_request("备份中的凭据数据无效"));
            }
            Some((vault, key))
        }
        None => None,
    };

    let config_dir = state
        .inner
        .config_store
        .path()
        .parent()
        .unwrap_or_else(|| FsPath::new("."))
        .to_path_buf();
    if let Some((vault, key)) = decoded_credentials {
        tokio::fs::create_dir_all(&config_dir)
            .await
            .map_err(|err| ApiError::internal(format!("写入凭据目录失败：{err}")))?;
        tokio::fs::write(config_dir.join("credentials.enc"), vault)
            .await
            .map_err(|err| ApiError::internal(format!("写入凭据库失败：{err}")))?;
        tokio::fs::write(config_dir.join("credentials.key"), key)
            .await
            .map_err(|err| ApiError::internal(format!("写入凭据密钥失败：{err}")))?;
    }
    state
        .inner
        .config_store
        .save(&backup.config)
        .await
        .map_err(|err| ApiError::internal(format!("写入配置失败：{err}")))?;

    Ok(Json(json!({ "restartRequired": true })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsUpdate {
    bind: Option<String>,
    port: Option<i64>,
    request_timeout_secs: Option<i64>,
    api_key: Option<String>,
}

async fn update_settings(
    State(state): State<AppState>,
    Json(input): Json<SettingsUpdate>,
) -> Result<Json<Value>, ApiError> {
    let current = state.config_snapshot().await;
    let mut next = current.clone();

    if let Some(raw_bind) = input.bind {
        let trimmed = raw_bind.trim();
        let parsed: IpAddr = trimmed
            .parse()
            .map_err(|_| ApiError::bad_request("监听地址需为 127.0.0.1 或 ::1"))?;
        if !parsed.is_loopback() {
            return Err(ApiError::bad_request("监听地址仅支持 127.0.0.1 或 ::1"));
        }
        next.gateway.bind = parsed.to_string();
    }

    if let Some(port) = input.port {
        if !(1024..=65535).contains(&port) {
            return Err(ApiError::bad_request("端口需为 1024–65535 的整数"));
        }
        next.gateway.port = port as u16;
    }

    if let Some(timeout) = input.request_timeout_secs {
        if !(5..=3600).contains(&timeout) {
            return Err(ApiError::bad_request("超时需为 5–3600 秒的整数"));
        }
        next.gateway.request_timeout_secs = timeout as u64;
    }

    if let Some(raw_key) = input.api_key {
        let key = raw_key.trim();
        let valid = (8..=128).contains(&key.len())
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
        if !valid {
            return Err(ApiError::bad_request(
                "API Key 需为 8–128 位字母、数字或 . _ -",
            ));
        }
        next.gateway.api_key = Some(key.to_string());
    }

    if next != current {
        state.persist_config(next.clone()).await?;
    }
    Ok(settings_json(&state, &next).await)
}

async fn fetch_provider_models(
    State(state): State<AppState>,
    Json(input): Json<probe::ModelsInput>,
) -> Result<Json<Value>, ApiError> {
    let cfg = state.config_snapshot().await;
    let settings = probe::resolve_settings(
        &cfg,
        input.id.as_deref(),
        input.api_key.as_deref(),
        input.headers.as_ref(),
        input.extra_body.as_ref(),
        input.client_identity,
    );
    let models = probe::fetch_models(
        &state.inner.http,
        input.protocol,
        &input.base_url,
        &settings,
    )
    .await
    .map_err(ApiError::bad_request)?;
    Ok(Json(json!({ "models": models })))
}

async fn test_provider_model(
    State(state): State<AppState>,
    Json(input): Json<probe::TestInput>,
) -> Result<Json<probe::TestResult>, ApiError> {
    let cfg = state.config_snapshot().await;
    let settings = probe::resolve_settings(
        &cfg,
        input.id.as_deref(),
        input.api_key.as_deref(),
        input.headers.as_ref(),
        input.extra_body.as_ref(),
        input.client_identity,
    );
    let result = probe::test_model(
        &state.inner.http,
        input.protocol,
        &input.base_url,
        &settings,
        &input.model,
    )
    .await
    .map_err(ApiError::bad_request)?;
    Ok(Json(result))
}

async fn detect_provider(
    State(state): State<AppState>,
    Json(input): Json<probe::DetectInput>,
) -> Result<Json<probe::DetectResult>, ApiError> {
    let cfg = state.config_snapshot().await;
    let settings = probe::resolve_settings(
        &cfg,
        input.id.as_deref(),
        input.api_key.as_deref(),
        input.headers.as_ref(),
        input.extra_body.as_ref(),
        input.client_identity,
    );
    let result = probe::detect_protocol(
        &state.inner.http,
        &input.base_url,
        &settings,
        input.model.as_deref(),
    )
    .await
    .map_err(ApiError::bad_request)?;
    Ok(Json(result))
}

async fn settings_json(state: &AppState, cfg: &antx_config::AppConfig) -> Json<Value> {
    let data_dir = state
        .inner
        .usage_store
        .path()
        .parent()
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_default();
    let runtime = state.runtime_snapshot().await;
    let (runtime_bind, runtime_port, restart_required) = match runtime {
        Some(r) => {
            let same_bind = cfg
                .gateway
                .bind
                .parse::<IpAddr>()
                .ok()
                .zip(r.bind.parse::<IpAddr>().ok())
                .is_some_and(|(a, b)| a == b)
                || cfg.gateway.bind == r.bind;
            let pending = !same_bind || r.port != cfg.gateway.port;
            (r.bind, r.port, pending)
        }
        None => (cfg.gateway.bind.clone(), cfg.gateway.port, false),
    };
    Json(json!({
        "bind": cfg.gateway.bind,
        "port": cfg.gateway.port,
        "requestTimeoutSecs": cfg.gateway.request_timeout_secs,
        "apiKey": cfg.gateway.api_key.clone().unwrap_or_default(),
        "configPath": state.inner.config_store.path().to_string_lossy(),
        "dataDir": data_dir,
        "runtimeBind": runtime_bind,
        "runtimePort": runtime_port,
        "restartRequired": restart_required,
    }))
}

async fn list_models(State(state): State<AppState>) -> Json<Value> {
    let cfg = state.config_snapshot().await;
    let names = enabled_models_with_plugins(&state, &cfg).await;
    let data: Vec<Value> = names
        .into_iter()
        .map(|id| json!({ "id": id, "object": "model", "created": 0, "owned_by": "antx" }))
        .collect();
    Json(json!({ "object": "list", "data": data }))
}

/// 普通供应商模型 + 已登录插件供应商的虚拟模型（`供应商ID/模型ID`），
/// 供 `/v1/models` 与内置 Agent 接入写入模型目录共用。
async fn enabled_models_with_plugins(state: &AppState, cfg: &AppConfig) -> Vec<String> {
    let plugin_providers = crate::plugin_bridge::virtual_providers(state).await;
    enabled_models_with_plugin_providers(cfg, &plugin_providers)
}

fn enabled_models_with_plugin_providers(
    cfg: &AppConfig,
    plugin_providers: &[ProviderConfig],
) -> Vec<String> {
    let mut names = enabled_models(cfg);
    for provider in plugin_providers.iter().filter(|provider| provider.enabled) {
        names.extend(provider.models.iter().cloned());
        names.extend(provider.model_map.keys().cloned());
    }
    unique_models(names)
}

fn enabled_models(cfg: &AppConfig) -> Vec<String> {
    let mut names = Vec::new();
    for p in cfg.providers.iter().filter(|p| p.enabled) {
        for m in &p.models {
            names.push(m.clone());
        }
        for alias in p.model_map.keys() {
            names.push(alias.clone());
        }
    }
    unique_models(names)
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

#[cfg(test)]
mod tests {
    use super::*;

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
                    "modelMap": { "plain-alias": "plain-model" }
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
        let merged = enabled_models_with_plugin_providers(&cfg, &plugins);
        assert_eq!(
            merged,
            vec![
                "plain-model".to_string(),
                "plain-alias".to_string(),
                "mock/mock-chat".to_string()
            ]
        );
    }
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

fn derive_provider_id(name: &str, existing: &[ProviderConfig]) -> String {
    let base: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let mut slug: String = base
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() {
        slug = format!(
            "provider-{}",
            uuid::Uuid::new_v4()
                .simple()
                .to_string()
                .chars()
                .take(8)
                .collect::<String>()
        );
    }

    if !existing.iter().any(|p| p.id == slug) {
        return slug;
    }
    for suffix in 2..10_000u32 {
        let candidate = format!("{slug}-{suffix}");
        if !existing.iter().any(|p| p.id == candidate) {
            return candidate;
        }
    }
    format!("provider-{}", uuid::Uuid::new_v4().simple())
}
