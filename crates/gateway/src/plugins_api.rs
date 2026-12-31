//! Management API for installed 「供应商接入」 plugins and the plugin market (`/api/plugins`).

use agentx_plugins::install::PluginError;
use agentx_plugins::runtime::PluginView;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::AppState;

pub(crate) fn add_routes(router: Router<AppState>) -> Router<AppState> {
    router
        .route("/api/plugins", get(list_plugins).delete(uninstall_plugin))
        .route("/api/plugins/install", post(install_plugin))
        .route("/api/plugins/enabled", post(set_plugin_enabled))
        .route("/api/plugins/options", put(set_plugin_options))
        .route("/api/plugins/market/refresh", post(refresh_plugin_market))
}

async fn list_plugins(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let plugins = state.inner.plugins.list().map_err(ApiError::internal)?;
    let market = state.inner.plugins.market();
    Ok(Json(json!({ "plugins": plugins, "market": market })))
}

async fn refresh_plugin_market(
    State(state): State<AppState>,
) -> Result<Json<agentx_plugins::MarketView>, ApiError> {
    let market = state
        .inner
        .plugins
        .refresh_market(&state.inner.http)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(market))
}

#[derive(Debug, Deserialize)]
struct InstallInput {
    spec: String,
}

async fn install_plugin(
    State(state): State<AppState>,
    Json(input): Json<InstallInput>,
) -> Result<Json<PluginView>, ApiError> {
    let spec = input.spec.trim();
    if spec.is_empty() {
        return Err(ApiError::bad_request(
            "请输入要安装的插件：npm 包名、GitHub 仓库或本地路径",
        ));
    }
    let view = state
        .inner
        .plugins
        .install(&state.inner.http, spec)
        .await
        .map_err(ApiError::from)?;
    state.inner.plugins.kick_providers(&state.inner.http);
    Ok(Json(view))
}

#[derive(Debug, Deserialize)]
struct SpecQuery {
    spec: String,
}

async fn uninstall_plugin(
    State(state): State<AppState>,
    Query(query): Query<SpecQuery>,
) -> Result<StatusCode, ApiError> {
    state
        .inner
        .plugins
        .uninstall(query.spec.trim())
        .await
        .map_err(ApiError::from)?;
    state.inner.plugins.kick_providers(&state.inner.http);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EnabledInput {
    spec: String,
    enabled: bool,
}

async fn set_plugin_enabled(
    State(state): State<AppState>,
    Json(input): Json<EnabledInput>,
) -> Result<Json<PluginView>, ApiError> {
    let view = state
        .inner
        .plugins
        .set_enabled(input.spec.trim(), input.enabled)
        .await
        .map_err(ApiError::from)?;
    state.inner.plugins.kick_providers(&state.inner.http);
    Ok(Json(view))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OptionsInput {
    spec: String,
    #[serde(default)]
    options: Option<Value>,
}

async fn set_plugin_options(
    State(state): State<AppState>,
    Json(input): Json<OptionsInput>,
) -> Result<Json<PluginView>, ApiError> {
    let view = state
        .inner
        .plugins
        .set_options(input.spec.trim(), input.options)
        .await
        .map_err(ApiError::from)?;
    state.inner.plugins.kick_providers(&state.inner.http);
    Ok(Json(view))
}

impl From<PluginError> for ApiError {
    fn from(err: PluginError) -> Self {
        match err {
            PluginError::Invalid(message) => ApiError::bad_request(message),
            PluginError::NotFound(message) => ApiError::not_found(message),
            PluginError::Conflict(message) => ApiError::conflict(message),
            PluginError::Network(message) => ApiError::bad_gateway(message),
            PluginError::Io(message) => ApiError::internal(message),
        }
    }
}
