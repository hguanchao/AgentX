//! 临时下架模型管理 API：查询与手动恢复。

use std::collections::HashMap;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::AppState;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DelistedModelView {
    provider_id: String,
    provider_name: String,
    upstream_model: String,
    reason: String,
    status: Option<u16>,
    detected_at_ms: i64,
    expires_at_ms: i64,
}

pub(super) async fn list_delisted_models(
    State(state): State<AppState>,
) -> Json<Vec<DelistedModelView>> {
    let cfg = state.config_snapshot().await;
    let names: HashMap<String, String> = cfg
        .providers
        .iter()
        .map(|provider| (provider.id.clone(), provider.name.clone()))
        .collect();
    let models = state
        .active_delisted_models()
        .into_iter()
        .map(|entry| DelistedModelView {
            provider_name: names
                .get(&entry.provider_id)
                .cloned()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(entry.provider_name),
            provider_id: entry.provider_id,
            upstream_model: entry.upstream_model,
            reason: entry.reason,
            status: entry.status,
            detected_at_ms: entry.detected_at_ms,
            expires_at_ms: entry.expires_at_ms,
        })
        .collect();
    Json(models)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RestoreDelistedRequest {
    provider_id: String,
    upstream_model: String,
}

pub(super) async fn restore_delisted_model(
    State(state): State<AppState>,
    Json(body): Json<RestoreDelistedRequest>,
) -> Response {
    let provider_id = body.provider_id.trim();
    let upstream_model = body.upstream_model.trim();
    if provider_id.is_empty() || upstream_model.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "缺少供应商或模型参数" })),
        )
            .into_response();
    }
    if state.restore_delisted_model(provider_id, upstream_model) {
        Json(json!({ "restored": true })).into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "未找到对应的临时下架记录" })),
        )
            .into_response()
    }
}
