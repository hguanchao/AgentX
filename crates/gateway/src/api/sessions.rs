use axum::extract::{Path, State};
use axum::Json;
use serde_json::Value;

use crate::error::ApiError;
use crate::{now_ms, AppState};

pub(super) async fn list_sessions(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let disabled = state
        .config_snapshot()
        .await
        .preferences
        .disabled_session_sources;
    let payload =
        tokio::task::spawn_blocking(move || agentx_sessions::list_sessions(now_ms(), &disabled))
            .await
            .map_err(|e| ApiError::internal(format!("读取本机会话失败：{e}")))?;
    serde_json::to_value(payload)
        .map(Json)
        .map_err(|e| ApiError::internal(e.to_string()))
}

pub(super) async fn get_session_detail(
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
    let detail = tokio::task::spawn_blocking(move || agentx_sessions::session_detail(&agent, &id))
        .await
        .map_err(|e| ApiError::internal(format!("读取会话详情失败：{e}")))?;
    let Some(detail) = detail else {
        return Err(ApiError::not_found("未找到会话"));
    };
    serde_json::to_value(detail)
        .map(Json)
        .map_err(|e| ApiError::internal(e.to_string()))
}
