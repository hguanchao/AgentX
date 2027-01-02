use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::{now_ms, AppState};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UsageQuery {
    range: Option<String>,
    tz_offset_minutes: Option<i32>,
}

pub(super) async fn get_usage(
    State(state): State<AppState>,
    Query(query): Query<UsageQuery>,
) -> Result<Json<Value>, ApiError> {
    let range = agentx_usage::UsageRange::parse(query.range.as_deref());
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
pub(super) struct UsageRequestsQuery {
    range: Option<String>,
    tz_offset_minutes: Option<i32>,
    limit: Option<usize>,
    offset: Option<usize>,
    security: Option<String>,
}

pub(super) async fn list_usage_requests(
    State(state): State<AppState>,
    Query(query): Query<UsageRequestsQuery>,
) -> Result<Json<Value>, ApiError> {
    let range = agentx_usage::UsageRange::parse(query.range.as_deref());
    let tz_offset_minutes = query.tz_offset_minutes.unwrap_or(0);
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let offset = query.offset.unwrap_or(0);
    let filter = agentx_usage::RequestSecurityFilter::parse(query.security.as_deref());
    let page = state
        .inner
        .usage_store
        .requests(
            range,
            now_ms(),
            tz_offset_minutes,
            limit,
            offset,
            filter,
        )
        .await
        .map_err(|e| ApiError::internal(format!("读取请求记录失败：{e}")))?;
    serde_json::to_value(page)
        .map(Json)
        .map_err(|e| ApiError::internal(e.to_string()))
}

pub(super) async fn get_usage_request_detail(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let detail = state
        .inner
        .usage_store
        .get_detail(id.trim())
        .await
        .map_err(|e| ApiError::internal(format!("读取请求排查信息失败：{e}")))?;
    Ok(Json(json!({ "detail": detail })))
}

pub(super) async fn clear_usage(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    state
        .inner
        .usage_store
        .clear()
        .await
        .map_err(|e| ApiError::internal(format!("清空用量记录失败：{e}")))?;
    Ok(StatusCode::NO_CONTENT)
}
