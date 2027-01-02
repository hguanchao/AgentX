//! 网关密钥管理 API：带名称、模型范围与有效期的附加访问密钥。

use agentx_config::{AppConfig, GatewayKeyConfig};
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::{now_ms, AppState};

const MIN_TTL_MS: i64 = 60_000;
const MAX_TTL_MS: i64 = 365 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GatewayKeyView {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub allowed_models: Vec<String>,
    pub expires_at_ms: Option<i64>,
    pub created_at_ms: i64,
    /// 脱敏后的密钥预览，完整值通过单独的读取接口获取。
    pub key_preview: String,
    pub expired: bool,
}

impl GatewayKeyView {
    fn from_config(key: &GatewayKeyConfig, now: i64) -> Self {
        Self {
            id: key.id.clone(),
            name: key.name.clone(),
            enabled: key.enabled,
            allowed_models: key.allowed_models.clone(),
            expires_at_ms: key.expires_at_ms,
            created_at_ms: key.created_at_ms,
            key_preview: mask_key(&key.key),
            expired: key.is_expired(now),
        }
    }
}

fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.trim().chars().collect();
    if chars.len() <= 4 {
        return "****".to_string();
    }
    let prefix: String = chars.iter().take(3).collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}...{suffix}")
}

fn validate_ttl(ttl_ms: i64) -> Result<i64, ApiError> {
    if !(MIN_TTL_MS..=MAX_TTL_MS).contains(&ttl_ms) {
        return Err(ApiError::bad_request(
            "有效期需在 1 分钟至 365 天之间",
        ));
    }
    Ok(ttl_ms)
}

fn validate_unique(cfg: &AppConfig, candidate: &GatewayKeyConfig, ignore_id: Option<&str>) -> Result<(), ApiError> {
    for other in cfg.gateway.keys.iter().filter(|key| Some(key.id.as_str()) != ignore_id) {
        if other.name.trim() == candidate.name.trim() {
            return Err(ApiError::conflict(format!(
                "网关密钥名称「{}」已存在",
                candidate.name.trim()
            )));
        }
        if other.key.trim() == candidate.key.trim() {
            return Err(ApiError::conflict("网关密钥值重复，请重新生成"));
        }
    }
    if cfg
        .gateway
        .api_key
        .as_deref()
        .map(str::trim)
        == Some(candidate.key.trim())
    {
        return Err(ApiError::conflict("网关密钥不能与主 API Key 相同"));
    }
    Ok(())
}

pub(super) async fn list_gateway_keys(State(state): State<AppState>) -> Json<Vec<GatewayKeyView>> {
    let cfg = state.config_snapshot().await;
    let now = now_ms();
    Json(
        cfg.gateway
            .keys
            .iter()
            .map(|key| GatewayKeyView::from_config(key, now))
            .collect(),
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GatewayKeyCreate {
    pub name: String,
    #[serde(default)]
    pub allowed_models: Vec<String>,
    #[serde(default)]
    pub ttl_ms: Option<i64>,
}

pub(super) async fn create_gateway_key(
    State(state): State<AppState>,
    Json(input): Json<GatewayKeyCreate>,
) -> Result<Response, ApiError> {
    let mut cfg = state.config_snapshot().await;
    let now = now_ms();
    let expires_at_ms = match input.ttl_ms {
        Some(ttl) => Some(now.saturating_add(validate_ttl(ttl)?)),
        None => None,
    };
    let key = GatewayKeyConfig {
        id: format!("gk-{}", uuid::Uuid::new_v4().simple()),
        name: input.name,
        key: format!("sk-{}", uuid::Uuid::new_v4().simple()),
        enabled: true,
        allowed_models: input.allowed_models,
        expires_at_ms,
        created_at_ms: now,
    }
    .normalized();
    key.validate().map_err(ApiError::bad_request)?;
    validate_unique(&cfg, &key, None)?;
    let view = GatewayKeyView::from_config(&key, now);
    cfg.gateway.keys.push(key);
    state.persist_config(cfg).await?;
    Ok((StatusCode::CREATED, Json(view)).into_response())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GatewayKeyUpdate {
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub allowed_models: Option<Vec<String>>,
    #[serde(default)]
    pub ttl_ms: Option<i64>,
    #[serde(default)]
    pub clear_expiry: Option<bool>,
}

pub(super) async fn update_gateway_key(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<GatewayKeyUpdate>,
) -> Result<Json<GatewayKeyView>, ApiError> {
    let mut cfg = state.config_snapshot().await;
    let Some(index) = cfg.gateway.keys.iter().position(|key| key.id == id) else {
        return Err(ApiError::not_found("未找到网关密钥"));
    };
    let now = now_ms();
    let mut updated = cfg.gateway.keys[index].clone();
    if let Some(name) = input.name {
        updated.name = name;
    }
    if let Some(enabled) = input.enabled {
        updated.enabled = enabled;
    }
    if let Some(allowed) = input.allowed_models {
        updated.allowed_models = allowed;
    }
    if let Some(ttl) = input.ttl_ms {
        updated.expires_at_ms = Some(now.saturating_add(validate_ttl(ttl)?));
    } else if input.clear_expiry == Some(true) {
        updated.expires_at_ms = None;
    }
    let updated = updated.normalized();
    updated.validate().map_err(ApiError::bad_request)?;
    validate_unique(&cfg, &updated, Some(&id))?;
    let view = GatewayKeyView::from_config(&updated, now);
    cfg.gateway.keys[index] = updated;
    state.persist_config(cfg).await?;
    Ok(Json(view))
}

pub(super) async fn delete_gateway_key(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let mut cfg = state.config_snapshot().await;
    let before = cfg.gateway.keys.len();
    cfg.gateway.keys.retain(|key| key.id != id);
    if cfg.gateway.keys.len() == before {
        return Err(ApiError::not_found("未找到网关密钥"));
    }
    state.persist_config(cfg).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn get_gateway_key_secret(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let cfg = state.config_snapshot().await;
    let key = cfg
        .gateway
        .keys
        .iter()
        .find(|key| key.id == id)
        .ok_or_else(|| ApiError::not_found("未找到网关密钥"))?;
    let mut response = Json(serde_json::json!({ "key": key.key })).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_key_hides_middle() {
        assert_eq!(mask_key("sk-1234567890abcd"), "sk-...abcd");
        assert_eq!(mask_key("abcd"), "****");
    }

    #[test]
    fn ttl_bounds_are_validated() {
        assert!(validate_ttl(60_000).is_ok());
        assert!(validate_ttl(59_999).is_err());
        assert!(validate_ttl(MAX_TTL_MS + 1).is_err());
    }
}
