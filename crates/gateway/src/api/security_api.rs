use agentx_config::SecurityConfig;
use axum::extract::State;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::AppState;

pub(super) async fn get_security(State(state): State<AppState>) -> Json<SecurityConfig> {
    Json(state.config_snapshot().await.security)
}

pub(super) async fn update_security(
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
        .filter(|rule| {
            !rule.kind.trim().is_empty()
                || !rule.prefix.trim().is_empty()
                || !rule.regex.trim().is_empty()
        })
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
pub(super) struct SecurityPreviewInput {
    text: String,
    #[serde(default)]
    config: Option<SecurityConfig>,
}

pub(super) async fn preview_security(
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
