use std::collections::{HashMap, HashSet};

use agentx_auth::SubscriptionKind;
use agentx_config::{
    is_valid_provider_id, normalize_api_keys, AppConfig, AuthMode, CapabilityTarget,
    ModelSettings, ProviderConfig, PublicProvider, SearchProviderChoice,
};
use agentx_core::{ClientIdentity, Protocol};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{clean_extra_body, clean_headers, clean_list, clean_map, clean_model_settings};
use crate::error::ApiError;
use crate::{probe, subscription, AppState};

pub(super) async fn list_providers(State(state): State<AppState>) -> Json<Vec<PublicProvider>> {
    let cfg = state.config_snapshot().await;
    Json(
        cfg.providers
            .iter()
            .map(ProviderConfig::to_public)
            .collect(),
    )
}

pub(super) async fn list_provider_balances(State(state): State<AppState>) -> Json<Value> {
    let cfg = state.config_snapshot().await;
    let balances = crate::balance::provider_balances(
        &state.inner.balances,
        &state.inner.http,
        &cfg.providers,
    )
    .await;
    Json(json!({ "balances": balances }))
}

pub(super) async fn get_provider(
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

/// Returns one saved API key in plain text for the editor's reveal/edit actions.
/// The response is marked `no-store` so the local WebView never caches it.
pub(super) async fn get_provider_key(
    State(state): State<AppState>,
    Path((id, index)): Path<(String, usize)>,
) -> Result<Response, ApiError> {
    let cfg = state.config_snapshot().await;
    let provider = cfg
        .providers
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| ApiError::not_found("未找到供应商"))?;
    let key = provider
        .api_keys
        .get(index)
        .ok_or_else(|| ApiError::not_found("未找到该密钥"))?;
    let mut response = Json(json!({ "key": key })).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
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
    pub available_models: Vec<String>,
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

pub(super) async fn create_provider(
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
        available_models: clean_list(input.available_models),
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
    super::agents::resync_connected_agents(&state).await;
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
    /// In-place replacements of saved keys by their zero-based index.
    pub update_api_keys: Option<Vec<ProviderKeyUpdate>>,
    pub models: Option<Vec<String>>,
    pub available_models: Option<Vec<String>>,
    pub model_map: Option<HashMap<String, String>>,
    pub model_settings: Option<HashMap<String, ModelSettings>>,
    pub enabled: Option<bool>,
    pub accent: Option<String>,
    pub headers: Option<HashMap<String, String>>,
    pub extra_body: Option<HashMap<String, Value>>,
    pub client_identity: Option<ClientIdentity>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderKeyUpdate {
    pub index: usize,
    pub key: String,
}

fn rename_model_target(target: &mut CapabilityTarget, old_id: &str, new_id: &str) {
    if let CapabilityTarget::Model(value) = target {
        let prefix = format!("{old_id}/");
        if let Some(rest) = value.trim().strip_prefix(&prefix) {
            *value = format!("{new_id}/{rest}");
        }
    }
}

fn rename_provider_references(cfg: &mut AppConfig, old_id: &str, new_id: &str) {
    for target in [
        &mut cfg.capabilities.vision,
        &mut cfg.capabilities.image,
        &mut cfg.capabilities.video,
        &mut cfg.capabilities.speech_to_text,
        &mut cfg.capabilities.text_to_speech,
    ] {
        rename_model_target(target, old_id, new_id);
    }
    if let SearchProviderChoice::Provider(id) = &mut cfg.capabilities.search.provider {
        if id.trim() == old_id {
            *id = new_id.to_string();
        }
    }
    for id in &mut cfg.security.skipped_providers {
        if id.trim() == old_id {
            *id = new_id.to_string();
        }
    }
    let prefix = format!("{old_id}/");
    for group in &mut cfg.route_groups {
        for candidate in &mut group.candidates {
            if let Some(rest) = candidate.strip_prefix(&prefix) {
                if !rest.is_empty() {
                    *candidate = format!("{new_id}/{rest}");
                }
            }
        }
    }
    for patterns in cfg.agent_model_scopes.values_mut() {
        for pattern in patterns {
            if let Some(rest) = pattern.strip_prefix(&prefix) {
                if !rest.is_empty() {
                    *pattern = format!("{new_id}/{rest}");
                }
            }
        }
    }
}

pub(super) async fn update_provider(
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
    let old_provider_id = cfg.providers[index].id.clone();
    let mut renamed_from: Option<String> = None;
    if let Some(raw) = input.id.as_deref() {
        let next = raw.trim();
        if !is_valid_provider_id(next) {
            return Err(ApiError::bad_request(
                "供应商 ID 仅支持小写字母、数字、点、下划线和连字符",
            ));
        }
        if next != old_provider_id {
            if cfg
                .providers
                .iter()
                .enumerate()
                .any(|(i, p)| i != index && p.id == next)
            {
                return Err(ApiError::conflict(format!("供应商 ID「{next}」已存在")));
            }
            renamed_from = Some(old_provider_id.clone());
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
        provider.base_urls.insert(
            provider.protocol.as_str().to_string(),
            provider.base_url.clone(),
        );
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
    if let Some(updates) = input.update_api_keys {
        for update in updates {
            if update.index >= provider.api_keys.len() {
                return Err(ApiError::bad_request("密钥索引超出范围"));
            }
            let key = update.key.trim().to_string();
            if key.is_empty() {
                return Err(ApiError::bad_request("API Key 不能为空"));
            }
            if provider
                .api_keys
                .iter()
                .enumerate()
                .any(|(other, existing)| other != update.index && existing == &key)
            {
                return Err(ApiError::bad_request(format!(
                    "API Key 与第 {} 个密钥重复",
                    provider
                        .api_keys
                        .iter()
                        .position(|existing| existing == &key)
                        .map(|position| position + 1)
                        .unwrap_or(0)
                )));
            }
            provider.api_keys[update.index] = key;
        }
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
    if let Some(models) = input.available_models {
        provider.available_models = clean_list(models);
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
    if let Some(old_id) = renamed_from.as_deref() {
        rename_provider_references(&mut cfg, old_id, &public.id);
    }
    state.persist_config(cfg).await?;
    if let Some(old_id) = renamed_from.as_deref() {
        super::agents::resync_agents_after_provider_rename(&state, old_id, &public.id).await;
    }
    super::agents::resync_connected_agents(&state).await;
    if public.id != id {
        state.inner.favicons.remove(&id).await;
    }
    Ok(Json(public))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EnabledPatch {
    enabled: bool,
}

pub(super) async fn set_provider_enabled(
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
    super::agents::resync_connected_agents(&state).await;
    Ok(Json(public))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ProviderOrderInput {
    ids: Vec<String>,
}

/// Persists the provider display order (which also drives agent model catalog order).
pub(super) async fn reorder_providers(
    State(state): State<AppState>,
    Json(input): Json<ProviderOrderInput>,
) -> Result<Json<Vec<PublicProvider>>, ApiError> {
    let mut cfg = state.config_snapshot().await;
    if input.ids.len() != cfg.providers.len() {
        return Err(ApiError::bad_request(
            "供应商排序列表与现有供应商数量不一致",
        ));
    }
    let mut remaining = cfg.providers.clone();
    let mut ordered = Vec::with_capacity(remaining.len());
    let mut seen = HashSet::new();
    for id in &input.ids {
        if !seen.insert(id.as_str()) {
            return Err(ApiError::bad_request(format!(
                "供应商「{id}」在排序列表中重复"
            )));
        }
        let Some(index) = remaining.iter().position(|provider| provider.id == *id) else {
            return Err(ApiError::bad_request(format!("未找到供应商「{id}」")));
        };
        ordered.push(remaining.remove(index));
    }
    let public: Vec<PublicProvider> = ordered.iter().map(ProviderConfig::to_public).collect();
    cfg.providers = ordered;
    state.persist_config(cfg).await?;
    super::agents::resync_connected_agents(&state).await;
    Ok(Json(public))
}

#[derive(Debug, Deserialize)]
pub(super) struct FaviconQuery {
    refresh: Option<String>,
}

/// Returns a provider's website icon, discovering and caching it on first use.
pub(super) async fn get_provider_favicon(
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
            headers.insert(
                "x-content-type-options",
                HeaderValue::from_static("nosniff"),
            );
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

pub(super) async fn delete_provider(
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
    super::agents::resync_connected_agents(&state).await;
    subscription::remove_provider_credentials(&state, &removed);
    state.inner.favicons.remove(&removed.id).await;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn fetch_provider_models(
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
    if let Some(id) = input.id.as_deref() {
        let cleaned = clean_list(models.clone());
        let mut latest = state.config_snapshot().await;
        if let Some(provider) = latest.providers.iter_mut().find(|p| p.id == id) {
            if provider.available_models != cleaned {
                provider.available_models = cleaned;
                if let Err(err) = state.persist_config(latest).await {
                    tracing::warn!(provider = %id, %err, "failed to persist fetched model list");
                }
            }
        }
    }
    Ok(Json(json!({ "models": models })))
}

pub(super) async fn test_provider_model(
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

pub(super) async fn detect_provider(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_provider_references_updates_capability_targets_and_security_policy() {
        let mut cfg = AppConfig::default();
        cfg.capabilities.image = CapabilityTarget::Model("old/m1".into());
        cfg.capabilities.vision = CapabilityTarget::Model("other/m2".into());
        cfg.capabilities.search.provider = SearchProviderChoice::Provider("old".into());
        cfg.security.skipped_providers = vec!["old".into(), "keep".into()];
        cfg.route_groups.push(agentx_config::RouteGroupConfig {
            id: "fast".into(),
            name: "快速".into(),
            enabled: true,
            strategy: Default::default(),
            candidates: vec!["old/m1".into(), "other/m2".into()],
        });
        cfg.agent_model_scopes
            .insert("codex".into(), vec!["old/m1".into(), "old/*".into(), "other/*".into()]);

        rename_provider_references(&mut cfg, "old", "new");

        assert_eq!(cfg.capabilities.image, CapabilityTarget::Model("new/m1".into()));
        assert_eq!(cfg.capabilities.vision, CapabilityTarget::Model("other/m2".into()));
        assert_eq!(cfg.capabilities.search.provider, SearchProviderChoice::Provider("new".into()));
        assert_eq!(cfg.security.skipped_providers, vec!["new".to_string(), "keep".to_string()]);
        assert_eq!(
            cfg.route_groups[0].candidates,
            vec!["new/m1".to_string(), "other/m2".to_string()]
        );
        assert_eq!(
            cfg.agent_model_scopes["codex"],
            vec!["new/m1".to_string(), "new/*".to_string(), "other/*".to_string()]
        );
    }
}
