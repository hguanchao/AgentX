use std::collections::HashMap;
use std::path::PathBuf;

use agentx_agents::{AgentContext, AgentInfo, AgentModel};
use agentx_config::AppConfig;
use axum::extract::{Path, State};
use axum::Json;
use serde::{Deserialize, Serialize};

use super::enabled_agent_models_with_plugins;
use crate::error::ApiError;
use crate::AppState;

/// 匹配单条可见范围：`*`、前缀通配 `provider/*` 或精确模型 ID。
fn scope_pattern_allows(patterns: &[String], model: &str) -> bool {
    if patterns.is_empty() {
        return true;
    }
    let model = model.trim();
    patterns.iter().any(|pattern| {
        let pattern = pattern.trim();
        if pattern == "*" {
            return true;
        }
        match pattern.strip_suffix('*') {
            Some(prefix) => model.starts_with(prefix),
            None => model == pattern,
        }
    })
}

/// 模型是否在该 Agent 的可见范围内（未配置或空列表表示全部可见）。
fn agent_model_allowed(cfg: &AppConfig, agent_id: &str, model: &str) -> bool {
    match cfg.agent_model_scopes.get(agent_id) {
        Some(patterns) => scope_pattern_allows(patterns, model),
        None => true,
    }
}

/// 按 Agent 可见范围过滤模型目录，用于写入该 Agent 的模型清单。
fn visible_models_for_agent(cfg: &AppConfig, agent_id: &str, models: &[AgentModel]) -> Vec<AgentModel> {
    let Some(patterns) = cfg.agent_model_scopes.get(agent_id) else {
        return models.to_vec();
    };
    if patterns.is_empty() {
        return models.to_vec();
    }
    models
        .iter()
        .filter(|model| scope_pattern_allows(patterns, &model.id))
        .cloned()
        .collect()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AgentModelRequest {
    model: String,
}

pub(super) async fn agent_context(state: &AppState, cfg: &AppConfig) -> AgentContext {
    let runtime = state.runtime_snapshot().await;
    let (bind, port) = runtime
        .map(|item| (item.bind, item.port))
        .unwrap_or_else(|| (cfg.gateway.bind.clone(), cfg.gateway.port));
    let host = match bind.as_str() {
        "" | "0.0.0.0" => "127.0.0.1".to_string(),
        "::" => "::1".to_string(),
        other => other.to_string(),
    };
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host
    };
    let gateway_base_url = format!("http://{host}:{port}");
    let backup_dir = state
        .inner
        .config_store
        .path()
        .parent()
        .map(|parent| parent.join("agent-backups"))
        .unwrap_or_else(|| PathBuf::from("agent-backups"));
    let api_key = cfg.gateway.api_key.clone().unwrap_or_default();
    if state.inner.agent_env_overrides {
        AgentContext::with_env_overrides(
            &state.inner.agent_home,
            backup_dir,
            gateway_base_url,
            api_key,
        )
    } else {
        AgentContext::new(
            &state.inner.agent_home,
            backup_dir,
            gateway_base_url,
            api_key,
        )
    }
}

pub(super) async fn list_agents(State(state): State<AppState>) -> Json<Vec<AgentInfo>> {
    let cfg = state.config_snapshot().await;
    let ctx = agent_context(&state, &cfg).await;
    Json(agentx_agents::list_agents(&ctx))
}

/// Rebuilds model catalogs of already-connected agents after providers change
/// (order, models, metadata) so their pickers stay in sync with AgentX.
pub(crate) async fn resync_connected_agents(state: &AppState) {
    let cfg = state.config_snapshot().await;
    let models = enabled_agent_models_with_plugins(state, &cfg).await;
    let ctx = agent_context(state, &cfg).await;
    for agent in agentx_agents::list_agents(&ctx) {
        if !agent.connected {
            continue;
        }
        let Some(model) = agent.model.as_deref() else {
            continue;
        };
        let agent_models = visible_models_for_agent(&cfg, &agent.id, &models);
        if let Err(err) =
            agentx_agents::connect_agent_with_catalog(&ctx, &agent.id, model, &agent_models)
        {
            tracing::warn!(agent = %agent.id, error = %err, "failed to resync connected agent catalog");
        }
    }
}

/// Rewrites previously connected agents when the shared gateway key rotates.
/// Agent configs still carry the old derived key at this point, so they are
/// detected with the previous config instead of the current one.
pub(crate) async fn resync_agents_after_key_rotation(
    state: &AppState,
    previous: &AppConfig,
) {
    let previous_ctx = agent_context(state, previous).await;
    let connected: Vec<(String, String)> = agentx_agents::list_agents(&previous_ctx)
        .into_iter()
        .filter(|agent| agent.connected)
        .filter_map(|agent| agent.model.map(|model| (agent.id, model)))
        .collect();
    if connected.is_empty() {
        return;
    }
    let cfg = state.config_snapshot().await;
    let models = enabled_agent_models_with_plugins(state, &cfg).await;
    let ctx = agent_context(state, &cfg).await;
    for (id, model) in connected {
        let agent_models = visible_models_for_agent(&cfg, &id, &models);
        if let Err(err) =
            agentx_agents::connect_agent_with_catalog(&ctx, &id, &model, &agent_models)
        {
            tracing::warn!(agent = %id, error = %err, "failed to resync agent after gateway key rotation");
        }
    }
}

/// Updates qualified model ids selected by connected agents after a custom
/// provider is renamed (`old-id/model` becomes `new-id/model`).
pub(crate) async fn resync_agents_after_provider_rename(
    state: &AppState,
    old_id: &str,
    new_id: &str,
) {
    let cfg = state.config_snapshot().await;
    let models = enabled_agent_models_with_plugins(state, &cfg).await;
    let ctx = agent_context(state, &cfg).await;
    let old_prefix = format!("{old_id}/");
    for agent in agentx_agents::list_agents(&ctx) {
        if !agent.connected {
            continue;
        }
        let Some(model) = agent.model.as_deref() else {
            continue;
        };
        let Some(rest) = model.strip_prefix(&old_prefix) else {
            continue;
        };
        let next_model = format!("{new_id}/{rest}");
        let agent_models = visible_models_for_agent(&cfg, &agent.id, &models);
        if let Err(err) =
            agentx_agents::connect_agent_with_catalog(&ctx, &agent.id, &next_model, &agent_models)
        {
            tracing::warn!(agent = %agent.id, error = %err, "failed to update agent model after provider rename");
        }
    }
}

pub(super) async fn connect_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<AgentModelRequest>,
) -> Result<Json<AgentInfo>, ApiError> {
    let cfg = state.config_snapshot().await;
    let ctx = agent_context(&state, &cfg).await;
    let model = input.model.trim();
    if model.is_empty() {
        return Err(ApiError::bad_request("模型不能为空"));
    }
    if !agent_model_allowed(&cfg, &id, model) {
        return Err(ApiError::bad_request(format!(
            "模型「{model}」不在该 Agent 的可见范围内，请先在可见模型设置中放开该模型"
        )));
    }
    let models = enabled_agent_models_with_plugins(&state, &cfg).await;
    let agent_models = visible_models_for_agent(&cfg, &id, &models);
    Ok(Json(agentx_agents::connect_agent_with_catalog(
        &ctx,
        &id,
        model,
        &agent_models,
    )?))
}

pub(super) async fn set_agent_model(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<AgentModelRequest>,
) -> Result<Json<AgentInfo>, ApiError> {
    let cfg = state.config_snapshot().await;
    let ctx = agent_context(&state, &cfg).await;
    let model = input.model.trim();
    if model.is_empty() {
        return Err(ApiError::bad_request("模型不能为空"));
    }
    if !agent_model_allowed(&cfg, &id, model) {
        return Err(ApiError::bad_request(format!(
            "模型「{model}」不在该 Agent 的可见范围内，请先在可见模型设置中放开该模型"
        )));
    }
    let models = enabled_agent_models_with_plugins(&state, &cfg).await;
    let agent_models = visible_models_for_agent(&cfg, &id, &models);
    Ok(Json(agentx_agents::connect_agent_with_catalog(
        &ctx,
        &id,
        model,
        &agent_models,
    )?))
}

pub(super) async fn disconnect_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AgentInfo>, ApiError> {
    let cfg = state.config_snapshot().await;
    let ctx = agent_context(&state, &cfg).await;
    Ok(Json(agentx_agents::disconnect_agent(&ctx, &id)?))
}

pub(super) async fn get_agent_model_scopes(
    State(state): State<AppState>,
) -> Json<HashMap<String, Vec<String>>> {
    let cfg = state.config_snapshot().await;
    Json(cfg.agent_model_scopes)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AgentScopeRequest {
    #[serde(default)]
    models: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AgentScopeResponse {
    agent_id: String,
    models: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    switched_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<AgentInfo>,
}

pub(super) async fn update_agent_model_scope(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<AgentScopeRequest>,
) -> Result<Json<AgentScopeResponse>, ApiError> {
    let cfg = state.config_snapshot().await;
    let live_agents = {
        let ctx = agent_context(&state, &cfg).await;
        tokio::task::spawn_blocking(move || agentx_agents::list_agents(&ctx))
            .await
            .unwrap_or_default()
    };
    let Some(info) = live_agents.iter().find(|agent| agent.id == id).cloned() else {
        return Err(ApiError::not_found(format!("未知的 Agent：{id}")));
    };
    let mut patterns: Vec<String> = Vec::new();
    for raw in &input.models {
        let pattern = raw.trim();
        if pattern.is_empty() {
            continue;
        }
        if pattern.chars().count() > 200 || pattern.chars().any(char::is_control) {
            return Err(ApiError::bad_request("模型范围条目需为 1–200 个字符且不能包含控制字符"));
        }
        if !patterns.iter().any(|existing| existing == pattern) {
            patterns.push(pattern.to_string());
        }
    }

    let mut next = cfg.clone();
    if patterns.is_empty() {
        next.agent_model_scopes.remove(&id);
    } else {
        next.agent_model_scopes.insert(id.clone(), patterns.clone());
    }
    let changed = next != cfg;
    if changed {
        state.persist_config(next.clone()).await?;
    }

    let mut switched_model = None;
    let mut warning = None;
    let mut updated_agent = None;
    if changed && info.connected {
        let ctx = agent_context(&state, &next).await;
        let all_models = enabled_agent_models_with_plugins(&state, &next).await;
        let visible = visible_models_for_agent(&next, &id, &all_models);
        let current = info.model.clone().filter(|model| !model.trim().is_empty());
        let target = match current {
            Some(model) if visible.iter().any(|item| item.id == model) => {
                Some((model, false))
            }
            _ => visible.first().map(|item| (item.id.clone(), true)),
        };
        match target {
            Some((model, is_switch)) => {
                match agentx_agents::connect_agent_with_catalog(&ctx, &id, &model, &visible) {
                    Ok(agent) => {
                        if is_switch {
                            switched_model = Some(model);
                        }
                        updated_agent = Some(agent);
                    }
                    Err(err) => {
                        warning = Some(format!("可见模型已保存，但同步 Agent 配置失败：{err}"));
                    }
                }
            }
            None => {
                warning = Some("可见模型范围未匹配到任何可用模型，当前 Agent 配置保持不变".into());
            }
        }
    }

    Ok(Json(AgentScopeResponse {
        agent_id: id,
        models: patterns,
        switched_model,
        warning,
        agent: updated_agent.or(Some(info)),
    }))
}

#[cfg(test)]
mod tests {
    use super::scope_pattern_allows;

    #[test]
    fn scope_patterns_support_exact_prefix_and_wildcard() {
        let patterns: Vec<String> = vec!["a/m1".into(), "b/*".into()];
        assert!(scope_pattern_allows(&patterns, "a/m1"));
        assert!(!scope_pattern_allows(&patterns, "a/m2"));
        assert!(scope_pattern_allows(&patterns, "b/anything"));
        assert!(!scope_pattern_allows(&patterns, "c/m3"));
        assert!(scope_pattern_allows(&["*".into()], "anything"));
        assert!(scope_pattern_allows(&[], "anything"));
    }
}
