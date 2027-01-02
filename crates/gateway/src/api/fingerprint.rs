//! 模型指纹检测 API：挑战列表、启动/查询/取消检测任务与历史记录。

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;

use crate::error::ApiError;
use crate::fingerprint::{self, FingerprintChallengeView, FingerprintRun};
use crate::AppState;

pub(super) async fn list_challenges() -> Json<Vec<FingerprintChallengeView>> {
    Json(fingerprint::challenge_views())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StartRunInput {
    #[serde(default)]
    pub models: Vec<String>,
}

pub(super) async fn start_run(
    State(state): State<AppState>,
    Json(input): Json<StartRunInput>,
) -> Result<(StatusCode, Json<FingerprintRun>), ApiError> {
    let mut models: Vec<String> = Vec::new();
    for raw in input.models {
        let model = raw.trim().to_string();
        if !model.is_empty() && !models.contains(&model) {
            models.push(model);
        }
    }
    let run = fingerprint::start_run(&state, &state.inner.fingerprints, models)
        .map_err(ApiError::bad_request)?;
    Ok((StatusCode::ACCEPTED, Json(run)))
}

pub(super) async fn get_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<FingerprintRun>, ApiError> {
    state
        .inner
        .fingerprints
        .get_run(&id)
        .map(Json)
        .ok_or_else(|| ApiError::not_found("未找到检测记录"))
}

pub(super) async fn cancel_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<FingerprintRun>, ApiError> {
    state
        .inner
        .fingerprints
        .cancel_run(&id)
        .map(Json)
        .ok_or_else(|| ApiError::not_found("未找到检测记录"))
}

pub(super) async fn list_history(State(state): State<AppState>) -> Json<Vec<FingerprintRun>> {
    Json(state.inner.fingerprints.list_history())
}

pub(super) async fn delete_history(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    if state.inner.fingerprints.delete_history(&id) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("未找到检测记录"))
    }
}
