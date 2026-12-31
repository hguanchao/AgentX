use std::path::PathBuf;

use agentx_agents::{AgentContext, AgentInfo};
use agentx_config::AppConfig;
use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;

use super::enabled_agent_models_with_plugins;
use crate::error::ApiError;
use crate::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AgentModelRequest {
    model: String,
}

async fn agent_context(state: &AppState, cfg: &AppConfig) -> AgentContext {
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
        if let Err(err) = agentx_agents::connect_agent_with_catalog(&ctx, &agent.id, model, &models)
        {
            tracing::warn!(agent = %agent.id, error = %err, "failed to resync connected agent catalog");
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
    let models = enabled_agent_models_with_plugins(&state, &cfg).await;
    Ok(Json(agentx_agents::connect_agent_with_catalog(
        &ctx,
        &id,
        &input.model,
        &models,
    )?))
}

pub(super) async fn set_agent_model(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<AgentModelRequest>,
) -> Result<Json<AgentInfo>, ApiError> {
    let cfg = state.config_snapshot().await;
    let ctx = agent_context(&state, &cfg).await;
    let models = enabled_agent_models_with_plugins(&state, &cfg).await;
    Ok(Json(agentx_agents::connect_agent_with_catalog(
        &ctx,
        &id,
        &input.model,
        &models,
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
