//! Management API for 「供应商接入」 (OpenCode provider/auth) plugins.

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::AppState;

pub(crate) fn add_routes(router: Router<AppState>) -> Router<AppState> {
    router
        .route("/api/plugin-providers", get(list_provider_plugins))
        .route(
            "/api/plugin-providers/refresh",
            post(refresh_provider_plugins),
        )
        .route("/api/plugin-providers/signout", post(signout_provider))
        .route("/api/plugin-providers/signin/prompt", post(signin_prompt))
        .route(
            "/api/plugin-providers/signin/validate",
            post(signin_validate),
        )
        .route("/api/plugin-providers/signin/start", post(signin_start))
        .route(
            "/api/plugin-providers/signin/complete",
            post(signin_complete),
        )
        .route("/api/plugin-providers/signin/status", get(signin_status))
        .route("/api/plugin-providers/signin/api-key", post(signin_api_key))
        .route("/api/plugin-providers/signin/cancel", post(signin_cancel))
        .route("/api/plugin-providers/models", post(set_provider_models))
        .route(
            "/api/plugin-providers/test-model",
            post(test_provider_model),
        )
        .route(
            "/api/plugin-providers/model-settings",
            post(set_provider_model_settings),
        )
        .route("/api/plugin-providers/auto-checkin", post(set_auto_checkin))
        .route("/api/plugin-providers/advanced", post(set_provider_advanced))
        .route("/api/plugin-providers/enabled", post(set_provider_enabled))
        .route("/api/plugin-providers/reorder", post(reorder_providers))
        .route("/api/plugin-providers/usage", get(provider_usage))
        .route("/api/plugin-providers/checkin", post(checkin_provider))
        .route("/api/plugin-providers/action", post(provider_action))
}

async fn list_provider_plugins(
    State(state): State<AppState>,
) -> Json<agentx_plugins::provider::ProviderCatalog> {
    state.inner.plugins.kick_providers(&state.inner.http);
    Json(state.inner.plugins.providers().catalog())
}

#[derive(Debug, Deserialize, Default)]
struct RefreshInput {
    #[serde(default)]
    provider: Option<String>,
}

async fn refresh_provider_plugins(
    State(state): State<AppState>,
    payload: Option<Json<RefreshInput>>,
) -> Json<agentx_plugins::provider::ProviderCatalog> {
    let manager = state.inner.plugins.providers();
    let provider = payload
        .and_then(|Json(input)| input.provider)
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty());
    let catalog = if let Some(provider_id) = provider {
        if !manager.is_current(state.inner.plugins.config_dir()) {
            manager
                .restart(state.inner.plugins.config_dir(), &state.inner.http)
                .await
        } else {
            manager.refresh_provider(&provider_id).await
        }
    } else {
        manager.refresh_providers().await
    };
    super::api::agents::resync_connected_agents(&state).await;
    Json(catalog)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SignoutInput {
    provider: String,
    account_key: String,
}

async fn signout_provider(
    State(state): State<AppState>,
    Json(input): Json<SignoutInput>,
) -> Result<Json<agentx_plugins::provider::ProviderCatalog>, ApiError> {
    let manager = state.inner.plugins.providers();
    manager
        .signout(input.provider.trim(), input.account_key.trim())
        .await
        .map_err(ApiError::bad_request)?;
    let catalog = manager
        .sync(state.inner.plugins.config_dir(), &state.inner.http)
        .await;
    super::api::agents::resync_connected_agents(&state).await;
    Ok(Json(catalog))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PromptInput {
    provider: String,
    method: usize,
    #[serde(default)]
    inputs: Value,
}

fn clean_inputs(inputs: Value) -> Value {
    if inputs.is_object() {
        inputs
    } else {
        json!({})
    }
}

async fn signin_prompt(
    State(state): State<AppState>,
    Json(input): Json<PromptInput>,
) -> Result<Json<Value>, ApiError> {
    let prompt = state
        .inner
        .plugins
        .providers()
        .signin_prompt(
            input.provider.trim(),
            input.method,
            &clean_inputs(input.inputs),
        )
        .await
        .map_err(ApiError::bad_request)?;
    Ok(Json(json!({ "prompt": prompt })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ValidateInput {
    provider: String,
    method: usize,
    key: String,
    #[serde(default)]
    value: String,
}

async fn signin_validate(
    State(state): State<AppState>,
    Json(input): Json<ValidateInput>,
) -> Result<Json<Value>, ApiError> {
    let error = state
        .inner
        .plugins
        .providers()
        .signin_validate(
            input.provider.trim(),
            input.method,
            &input.key,
            &input.value,
        )
        .await
        .map_err(ApiError::bad_request)?;
    Ok(Json(json!({ "error": error })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartInput {
    provider: String,
    method: usize,
    #[serde(default)]
    inputs: Value,
    #[serde(default)]
    again: Option<String>,
}

async fn signin_start(
    State(state): State<AppState>,
    Json(input): Json<StartInput>,
) -> Result<Json<agentx_plugins::provider::SignInAuthorizeView>, ApiError> {
    let manager = state.inner.plugins.providers();
    let provider = input.provider.trim().to_string();
    let view = manager
        .signin_authorize(
            &provider,
            input.method,
            &clean_inputs(input.inputs),
            input.again.as_deref(),
        )
        .await
        .map_err(ApiError::bad_request)?;
    if view.flow != "code" {
        manager.spawn_signin_wait(view.session.clone(), provider);
    }
    Ok(Json(view))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompleteInput {
    session: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    provider: Option<String>,
}

async fn signin_complete(
    State(state): State<AppState>,
    Json(input): Json<CompleteInput>,
) -> Result<Json<Value>, ApiError> {
    let manager = state.inner.plugins.providers();
    manager
        .signin_callback(input.session.trim(), input.code.trim())
        .await
        .map_err(ApiError::bad_request)?;
    if let Some(provider) = input
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        manager.refresh_provider(provider).await;
    } else {
        manager.refresh_providers().await;
    }
    super::api::agents::resync_connected_agents(&state).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
struct StatusQuery {
    session: String,
}

async fn signin_status(
    State(state): State<AppState>,
    Query(query): Query<StatusQuery>,
) -> Json<agentx_plugins::provider::SignInStatus> {
    let status = state
        .inner
        .plugins
        .providers()
        .signin_status(query.session.trim());
    if status.as_ref().is_some_and(|status| status.status == "ok") {
        super::api::agents::resync_connected_agents(&state).await;
    }
    Json(status.unwrap_or(agentx_plugins::provider::SignInStatus {
        session: query.session,
        status: "unknown".into(),
        error: None,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiKeyInput {
    provider: String,
    method: usize,
    #[serde(default)]
    inputs: Value,
    #[serde(default)]
    key: String,
    #[serde(default)]
    again: Option<String>,
}

async fn signin_api_key(
    State(state): State<AppState>,
    Json(input): Json<ApiKeyInput>,
) -> Result<Json<Value>, ApiError> {
    let manager = state.inner.plugins.providers();
    manager
        .signin_api_key(
            input.provider.trim(),
            input.method,
            &clean_inputs(input.inputs),
            input.key.trim(),
            input.again.as_deref(),
        )
        .await
        .map_err(ApiError::bad_request)?;
    super::api::agents::resync_connected_agents(&state).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Debug, Deserialize)]
struct CancelInput {
    session: String,
}

async fn signin_cancel(
    State(state): State<AppState>,
    Json(input): Json<CancelInput>,
) -> Json<Value> {
    state
        .inner
        .plugins
        .providers()
        .signin_cancel(input.session.trim())
        .await;
    Json(json!({ "ok": true }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProviderModelsInput {
    provider: String,
    #[serde(default)]
    models: Vec<String>,
    #[serde(default)]
    extra_models: Vec<String>,
}

async fn set_provider_models(
    State(state): State<AppState>,
    Json(input): Json<ProviderModelsInput>,
) -> Result<Json<agentx_plugins::provider::ProviderCatalog>, ApiError> {
    let catalog = state
        .inner
        .plugins
        .providers()
        .set_provider_models(input.provider.trim(), input.models, input.extra_models)
        .map_err(ApiError::bad_request)?;
    super::api::agents::resync_connected_agents(&state).await;
    Ok(Json(catalog))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProviderModelSettingsInput {
    provider: String,
    model: String,
    #[serde(default)]
    settings: Option<agentx_plugins::provider::ProviderModelSettings>,
}

async fn set_provider_model_settings(
    State(state): State<AppState>,
    Json(input): Json<ProviderModelSettingsInput>,
) -> Result<Json<agentx_plugins::provider::ProviderCatalog>, ApiError> {
    let catalog = state
        .inner
        .plugins
        .providers()
        .set_model_settings(input.provider.trim(), input.model.trim(), input.settings)
        .map_err(ApiError::bad_request)?;
    super::api::agents::resync_connected_agents(&state).await;
    Ok(Json(catalog))
}

#[derive(Debug, Deserialize)]
struct ProviderModelTestInput {
    provider: String,
    model: String,
}

/// Sends a minimal probe through the local plugin bridge so plugin providers get the same
/// model reachability test as custom API providers.
async fn test_provider_model(
    State(state): State<AppState>,
    Json(input): Json<ProviderModelTestInput>,
) -> Result<Json<crate::probe::TestResult>, ApiError> {
    let provider_id = input.provider.trim();
    let model_id = input.model.trim();
    let manager = state.inner.plugins.providers();
    let provider = manager
        .provider(provider_id)
        .ok_or_else(|| ApiError::bad_request(format!("未找到插件供应商：{provider_id}")))?;
    let model = provider
        .models
        .iter()
        .find(|item| item.id == model_id)
        .ok_or_else(|| ApiError::bad_request(format!("未找到模型：{model_id}")))?;
    let proto = match model.protocol.as_str() {
        "anthropic" => agentx_plugins::provider::PluginProtocol::Anthropic,
        "responses" => agentx_plugins::provider::PluginProtocol::Responses,
        "chat" => agentx_plugins::provider::PluginProtocol::Chat,
        _ => {
            return Err(ApiError::bad_request(format!(
                "模型 {model_id} 暂不支持转发，无法测试"
            )));
        }
    };
    if !provider.signed_in {
        return Err(ApiError::bad_request(format!(
            "{} 尚未登录账号，无法测试模型",
            provider.name
        )));
    }
    let api_keys: Vec<String> = provider
        .accounts
        .iter()
        .map(|account| account.key.trim().to_string())
        .filter(|key| !key.is_empty())
        .collect();
    if api_keys.is_empty() {
        return Err(ApiError::bad_request(format!(
            "{} 没有可用账号，无法测试模型",
            provider.name
        )));
    }
    let cfg = state.config_snapshot().await;
    let root = crate::plugin_bridge::bridge_root(&state, &cfg)
        .await
        .ok_or_else(|| ApiError::bad_request("本地网关未启动，无法测试模型"))?;
    let base_url = format!("{root}/{}/{}/v1", provider.id, proto.as_str());
    let settings = crate::probe::ProbeSettings {
        api_key: api_keys[0].clone(),
        api_keys,
        headers: provider.headers.clone(),
        extra_body: provider.extra_body.clone(),
        client_identity: provider.client_identity,
    };
    let result = crate::probe::test_model(
        &state.inner.http,
        crate::plugin_bridge::agentx_protocol(proto),
        &base_url,
        &settings,
        &model.id,
    )
    .await
    .map_err(ApiError::bad_request)?;
    Ok(Json(result))
}

#[derive(Debug, Deserialize)]
struct ProviderAutoCheckinInput {
    provider: String,
    enabled: bool,
}

async fn set_auto_checkin(
    State(state): State<AppState>,
    Json(input): Json<ProviderAutoCheckinInput>,
) -> Result<Json<agentx_plugins::provider::ProviderCatalog>, ApiError> {
    let catalog = state
        .inner
        .plugins
        .providers()
        .set_provider_auto_checkin(input.provider.trim(), input.enabled)
        .map_err(ApiError::bad_request)?;
    Ok(Json(catalog))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProviderAdvancedInput {
    provider: String,
    #[serde(default)]
    headers: HashMap<String, String>,
    #[serde(default)]
    extra_body: HashMap<String, Value>,
    #[serde(default)]
    client_identity: Option<agentx_core::ClientIdentity>,
}

async fn set_provider_advanced(
    State(state): State<AppState>,
    Json(input): Json<ProviderAdvancedInput>,
) -> Result<Json<agentx_plugins::provider::ProviderCatalog>, ApiError> {
    let catalog = state
        .inner
        .plugins
        .providers()
        .set_provider_advanced(
            input.provider.trim(),
            input.headers,
            input.extra_body,
            input.client_identity.unwrap_or_default(),
        )
        .map_err(ApiError::bad_request)?;
    super::api::agents::resync_connected_agents(&state).await;
    Ok(Json(catalog))
}

#[derive(Debug, Deserialize)]
struct ProviderEnabledInput {
    provider: String,
    enabled: bool,
}

async fn set_provider_enabled(
    State(state): State<AppState>,
    Json(input): Json<ProviderEnabledInput>,
) -> Result<Json<agentx_plugins::provider::ProviderCatalog>, ApiError> {
    let catalog = state
        .inner
        .plugins
        .providers()
        .set_provider_enabled(input.provider.trim(), input.enabled)
        .map_err(ApiError::bad_request)?;
    super::api::agents::resync_connected_agents(&state).await;
    Ok(Json(catalog))
}

#[derive(Debug, Deserialize)]
struct ProviderOrderInput {
    #[serde(default)]
    ids: Vec<String>,
}

async fn reorder_providers(
    State(state): State<AppState>,
    Json(input): Json<ProviderOrderInput>,
) -> Result<Json<agentx_plugins::provider::ProviderCatalog>, ApiError> {
    let catalog = state
        .inner
        .plugins
        .providers()
        .set_provider_order(input.ids)
        .map_err(ApiError::bad_request)?;
    super::api::agents::resync_connected_agents(&state).await;
    Ok(Json(catalog))
}

#[derive(Debug, Deserialize)]
struct ProviderUsageQuery {
    provider: String,
    #[serde(default)]
    account: Option<String>,
}

async fn provider_usage(
    State(state): State<AppState>,
    Query(query): Query<ProviderUsageQuery>,
) -> Result<Json<Value>, ApiError> {
    let usage = state
        .inner
        .plugins
        .providers()
        .provider_usage(
            query.provider.trim(),
            query.account.as_deref().unwrap_or(""),
        )
        .await
        .map_err(ApiError::bad_gateway)?;
    Ok(Json(usage))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProviderCheckinInput {
    provider: String,
    #[serde(default)]
    account_key: Option<String>,
}

async fn checkin_provider(
    State(state): State<AppState>,
    Json(input): Json<ProviderCheckinInput>,
) -> Result<Json<agentx_plugins::provider::ProviderCatalog>, ApiError> {
    let catalog = state
        .inner
        .plugins
        .providers()
        .provider_checkin(input.provider.trim(), input.account_key.as_deref())
        .await
        .map_err(ApiError::bad_gateway)?;
    Ok(Json(catalog))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProviderActionInput {
    provider: String,
    #[serde(default)]
    account_key: Option<String>,
    action_id: String,
}

async fn provider_action(
    State(state): State<AppState>,
    Json(input): Json<ProviderActionInput>,
) -> Result<Json<Value>, ApiError> {
    let result = state
        .inner
        .plugins
        .providers()
        .provider_action(
            input.provider.trim(),
            input.account_key.as_deref().unwrap_or(""),
            input.action_id.trim(),
        )
        .await
        .map_err(ApiError::bad_gateway)?;
    Ok(Json(result))
}
