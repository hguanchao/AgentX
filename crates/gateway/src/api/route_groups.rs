//! 路由组管理 API：把多个 `供应商ID/模型ID` 候选组合为 `group/<id>` 虚拟模型。

use agentx_config::{is_valid_provider_id, AppConfig, RouteGroupConfig, RouteGroupStrategy};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::AppState;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RouteGroupView {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub strategy: RouteGroupStrategy,
    pub candidates: Vec<String>,
    /// 客户端使用的虚拟模型 ID：`group/<id>`。
    pub model_id: String,
}

impl From<&RouteGroupConfig> for RouteGroupView {
    fn from(group: &RouteGroupConfig) -> Self {
        Self {
            id: group.id.clone(),
            name: group.name.clone(),
            enabled: group.enabled,
            strategy: group.strategy,
            candidates: group.candidates.clone(),
            model_id: group.model_id(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RouteGroupInput {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub strategy: Option<RouteGroupStrategy>,
    #[serde(default)]
    pub candidates: Vec<String>,
}

fn build_group(
    id: String,
    existing_enabled: bool,
    input: RouteGroupInput,
) -> Result<RouteGroupConfig, ApiError> {
    let group = RouteGroupConfig {
        id,
        name: input.name,
        enabled: input.enabled.unwrap_or(existing_enabled),
        strategy: input.strategy.unwrap_or_default(),
        candidates: input.candidates,
    }
    .normalized();
    group.validate().map_err(ApiError::bad_request)?;
    Ok(group)
}

/// 校验每个候选引用的供应商仍然存在，避免保存后才在运行期静默跳过。
fn validate_candidate_providers(cfg: &AppConfig, group: &RouteGroupConfig) -> Result<(), ApiError> {
    for candidate in &group.candidates {
        let provider_id = candidate
            .split_once('/')
            .map(|(provider_id, _)| provider_id)
            .unwrap_or_default();
        if !cfg
            .providers
            .iter()
            .any(|provider| provider.id == provider_id)
        {
            return Err(ApiError::bad_request(format!(
                "路由组「{}」的候选「{candidate}」绑定的供应商不存在",
                group.name
            )));
        }
    }
    Ok(())
}

fn derive_group_id(cfg: &AppConfig) -> String {
    for index in 1..=9999 {
        let candidate = format!("group-{index}");
        if !cfg.route_groups.iter().any(|group| group.id == candidate) {
            return candidate;
        }
    }
    format!("group-{}", uuid::Uuid::new_v4().simple())
}

pub(super) async fn list_route_groups(State(state): State<AppState>) -> Json<Vec<RouteGroupView>> {
    let cfg = state.config_snapshot().await;
    Json(cfg.route_groups.iter().map(RouteGroupView::from).collect())
}

pub(super) async fn create_route_group(
    State(state): State<AppState>,
    Json(input): Json<RouteGroupInput>,
) -> Result<Response, ApiError> {
    let mut cfg = state.config_snapshot().await;
    let id = input
        .id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| derive_group_id(&cfg));
    if !is_valid_provider_id(&id) {
        return Err(ApiError::bad_request(
            "路由组 ID 仅支持小写字母、数字、点、下划线和连字符",
        ));
    }
    if cfg.route_groups.iter().any(|group| group.id == id) {
        return Err(ApiError::conflict(format!("路由组 ID「{id}」已存在")));
    }
    let group = build_group(id, true, input)?;
    validate_candidate_providers(&cfg, &group)?;
    let view = RouteGroupView::from(&group);
    cfg.route_groups.push(group);
    state.persist_config(cfg).await?;
    super::agents::resync_connected_agents(&state).await;
    Ok((StatusCode::CREATED, Json(view)).into_response())
}

pub(super) async fn update_route_group(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<RouteGroupInput>,
) -> Result<Json<RouteGroupView>, ApiError> {
    let mut cfg = state.config_snapshot().await;
    let Some(index) = cfg.route_groups.iter().position(|group| group.id == id) else {
        return Err(ApiError::not_found("未找到路由组"));
    };
    if input
        .id
        .as_deref()
        .map(str::trim)
        .is_some_and(|value| !value.is_empty() && value != id)
    {
        return Err(ApiError::bad_request("路由组 ID 保存后不可修改"));
    }
    let current_enabled = cfg.route_groups[index].enabled;
    let group = build_group(id, current_enabled, input)?;
    validate_candidate_providers(&cfg, &group)?;
    let view = RouteGroupView::from(&group);
    cfg.route_groups[index] = group;
    state.persist_config(cfg).await?;
    super::agents::resync_connected_agents(&state).await;
    Ok(Json(view))
}

pub(super) async fn delete_route_group(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let mut cfg = state.config_snapshot().await;
    let before = cfg.route_groups.len();
    cfg.route_groups.retain(|group| group.id != id);
    if cfg.route_groups.len() == before {
        return Err(ApiError::not_found("未找到路由组"));
    }
    state.persist_config(cfg).await?;
    super::agents::resync_connected_agents(&state).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentx_config::ProviderConfig;
    use std::collections::HashMap;

    fn provider(id: &str) -> ProviderConfig {
        let mut p: ProviderConfig = serde_json::from_value(serde_json::json!({
            "id": id,
            "name": id,
            "protocol": "openai",
            "baseUrl": "https://example.test/v1",
            "models": ["m1", "m2"]
        }))
        .unwrap();
        p.model_map = HashMap::from([("alias".to_string(), "m1".to_string())]);
        p
    }

    #[test]
    fn build_group_normalizes_and_validates() {
        let group = build_group(
            "fast".into(),
            true,
            RouteGroupInput {
                id: None,
                name: " 快速 ".into(),
                enabled: None,
                strategy: Some(RouteGroupStrategy::RoundRobin),
                candidates: vec![" a/m1 ".into(), "b/m2".into()],
            },
        )
        .unwrap();
        assert_eq!(group.name, "快速");
        assert_eq!(group.candidates, vec!["a/m1", "b/m2"]);
        assert!(group.enabled);
        assert_eq!(group.strategy, RouteGroupStrategy::RoundRobin);

        let err = build_group(
            "fast".into(),
            true,
            RouteGroupInput {
                id: None,
                name: "x".into(),
                enabled: None,
                strategy: None,
                candidates: vec!["m1".into()],
            },
        )
        .unwrap_err();
        assert!(format!("{err:?}").contains("格式无效"));
    }

    #[test]
    fn candidate_providers_must_exist() {
        let mut cfg = AppConfig::default();
        cfg.providers.push(provider("a"));
        let group = build_group(
            "fast".into(),
            true,
            RouteGroupInput {
                id: None,
                name: "快速".into(),
                enabled: None,
                strategy: None,
                candidates: vec!["a/m1".into()],
            },
        )
        .unwrap();
        assert!(validate_candidate_providers(&cfg, &group).is_ok());

        let missing = RouteGroupConfig {
            candidates: vec!["ghost/m1".into()],
            ..group
        };
        let err = validate_candidate_providers(&cfg, &missing).unwrap_err();
        assert!(format!("{err:?}").contains("供应商不存在"));
    }

    #[test]
    fn derived_group_id_skips_existing() {
        let mut cfg = AppConfig::default();
        cfg.route_groups.push(RouteGroupConfig {
            id: "group-1".into(),
            ..Default::default()
        });
        assert_eq!(derive_group_id(&cfg), "group-2");
    }
}
