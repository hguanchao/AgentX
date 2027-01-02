//! Agent 配置方案管理 API：保存当前接入配置、配置漂移检测、一键应用与删除。

use agentx_agents::AgentInfo;
use agentx_config::AppConfig;
use axum::extract::{Path, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::agents::agent_context;
use super::enabled_agent_models_with_plugins;
use crate::agent_profiles::{
    AgentProfile, AgentProfileEntry, CreateProfileError,
};
use crate::error::ApiError;
use crate::AppState;

async fn live_agents(state: &AppState, cfg: &AppConfig) -> Vec<AgentInfo> {
    let ctx = agent_context(state, cfg).await;
    tokio::task::spawn_blocking(move || agentx_agents::list_agents(&ctx))
        .await
        .unwrap_or_default()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ProfileDriftView {
    agent_id: String,
    agent_name: String,
    expected_model: String,
    actual_model: Option<String>,
    /// matched | model_changed | disconnected | missing
    state: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AgentProfileView {
    #[serde(flatten)]
    profile: AgentProfile,
    drift: Vec<ProfileDriftView>,
    drifted: usize,
    in_sync: bool,
}

fn build_view(profile: AgentProfile, live: &[AgentInfo]) -> AgentProfileView {
    let mut drift = Vec::with_capacity(profile.entries.len());
    for entry in &profile.entries {
        let live_agent = live.iter().find(|agent| agent.id == entry.agent_id);
        let (state, actual_model) = match live_agent {
            None => ("missing", None),
            Some(agent) if !agent.detected => ("missing", None),
            Some(agent) if !agent.connected => ("disconnected", agent.model.clone()),
            Some(agent) if agent.model.as_deref() == Some(entry.model.as_str()) => {
                ("matched", agent.model.clone())
            }
            Some(agent) => ("model_changed", agent.model.clone()),
        };
        let agent_name = if entry.agent_name.trim().is_empty() {
            live_agent
                .map(|agent| agent.name.clone())
                .unwrap_or_else(|| entry.agent_id.clone())
        } else {
            entry.agent_name.clone()
        };
        drift.push(ProfileDriftView {
            agent_id: entry.agent_id.clone(),
            agent_name,
            expected_model: entry.model.clone(),
            actual_model,
            state,
        });
    }
    let drifted = drift.iter().filter(|item| item.state != "matched").count();
    let in_sync = drifted == 0;
    AgentProfileView {
        profile,
        drift,
        drifted,
        in_sync,
    }
}

pub(super) async fn list_profiles(State(state): State<AppState>) -> Json<Vec<AgentProfileView>> {
    let cfg = state.config_snapshot().await;
    let live = live_agents(&state, &cfg).await;
    let views = state
        .inner
        .agent_profiles
        .list()
        .into_iter()
        .map(|profile| build_view(profile, &live))
        .collect();
    Json(views)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CreateProfileEntry {
    agent_id: String,
    #[serde(default)]
    agent_name: String,
    model: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CreateProfileRequest {
    name: String,
    /// 省略时保存当前已接入 Agent 的模型选择；显式传入时使用给定条目。
    #[serde(default)]
    entries: Option<Vec<CreateProfileEntry>>,
}

pub(super) async fn create_profile(
    State(state): State<AppState>,
    Json(input): Json<CreateProfileRequest>,
) -> Result<Json<AgentProfileView>, ApiError> {
    let cfg = state.config_snapshot().await;
    let live = live_agents(&state, &cfg).await;
    let raw_entries: Vec<CreateProfileEntry> = match input.entries {
        Some(items) => items,
        None => live
            .iter()
            .filter(|agent| agent.connected && agent.detected)
            .filter_map(|agent| {
                let model = agent.model.clone()?;
                Some(CreateProfileEntry {
                    agent_id: agent.id.clone(),
                    agent_name: agent.name.clone(),
                    model,
                })
            })
            .collect(),
    };
    let mut entries: Vec<AgentProfileEntry> = Vec::new();
    for item in raw_entries {
        let agent_id = item.agent_id.trim().to_string();
        let model = item.model.trim().to_string();
        if agent_id.is_empty() || model.is_empty() {
            continue;
        }
        if entries.iter().any(|entry| entry.agent_id == agent_id) {
            continue;
        }
        let agent_name = live
            .iter()
            .find(|agent| agent.id == agent_id)
            .map(|agent| agent.name.clone())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(item.agent_name);
        entries.push(AgentProfileEntry {
            agent_id,
            agent_name,
            model,
        });
    }
    let profile = state
        .inner
        .agent_profiles
        .create(&input.name, entries, crate::now_ms())
        .map_err(|err| match err {
            CreateProfileError::Invalid(message) => ApiError::bad_request(message),
            CreateProfileError::Duplicate(message) => ApiError::conflict(message),
        })?;
    Ok(Json(build_view(profile, &live)))
}

pub(super) async fn delete_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if state.inner.agent_profiles.delete(&id) {
        Ok(Json(json!({ "deleted": true })))
    } else {
        Err(ApiError::not_found("配置方案不存在或已删除"))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ApplyResultItem {
    agent_id: String,
    agent_name: String,
    model: String,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ApplyProfileResponse {
    profile_id: String,
    applied: usize,
    failed: usize,
    results: Vec<ApplyResultItem>,
}

pub(super) async fn apply_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApplyProfileResponse>, ApiError> {
    let profile = state
        .inner
        .agent_profiles
        .get(&id)
        .ok_or_else(|| ApiError::not_found("配置方案不存在或已删除"))?;
    let cfg = state.config_snapshot().await;
    let models = enabled_agent_models_with_plugins(&state, &cfg).await;
    let ctx = agent_context(&state, &cfg).await;
    let response = tokio::task::spawn_blocking(move || {
        let mut results = Vec::with_capacity(profile.entries.len());
        for entry in &profile.entries {
            let agent_name = if entry.agent_name.trim().is_empty() {
                entry.agent_id.clone()
            } else {
                entry.agent_name.clone()
            };
            if !models.iter().any(|model| model.id == entry.model) {
                results.push(ApplyResultItem {
                    agent_id: entry.agent_id.clone(),
                    agent_name,
                    model: entry.model.clone(),
                    ok: false,
                    error: Some(format!(
                        "模型「{}」已不在可用模型目录中，请先恢复或调整方案",
                        entry.model
                    )),
                });
                continue;
            }
            match agentx_agents::connect_agent_with_catalog(
                &ctx,
                &entry.agent_id,
                &entry.model,
                &models,
            ) {
                Ok(_) => results.push(ApplyResultItem {
                    agent_id: entry.agent_id.clone(),
                    agent_name,
                    model: entry.model.clone(),
                    ok: true,
                    error: None,
                }),
                Err(err) => results.push(ApplyResultItem {
                    agent_id: entry.agent_id.clone(),
                    agent_name,
                    model: entry.model.clone(),
                    ok: false,
                    error: Some(err.to_string()),
                }),
            }
        }
        let applied = results.iter().filter(|item| item.ok).count();
        let failed = results.len() - applied;
        ApplyProfileResponse {
            profile_id: profile.id.clone(),
            applied,
            failed,
            results,
        }
    })
    .await
    .map_err(|err| ApiError::internal(format!("应用配置方案失败：{err}")))?;
    Ok(Json(response))
}
