//! 一键体检：只读检查网关、供应商、路由组、网关密钥、智能体与安全防护的状态。

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use crate::AppState;

pub(super) async fn doctor(State(state): State<AppState>) -> Json<Value> {
    let cfg = state.config_snapshot().await;
    let runtime = state.runtime_snapshot().await;
    let now = crate::now_ms();
    let mut warnings: Vec<String> = Vec::new();

    for provider in cfg.providers.iter().filter(|provider| provider.enabled) {
        match provider.auth_mode {
            agentx_config::AuthMode::ApiKey => {
                if provider.api_keys.iter().all(|key| key.trim().is_empty()) {
                    warnings.push(format!("供应商「{}」已启用但未配置 API Key", provider.name));
                }
            }
            agentx_config::AuthMode::Subscription => {
                let enabled_accounts = provider
                    .accounts
                    .iter()
                    .filter(|account| account.enabled)
                    .count();
                if enabled_accounts == 0 {
                    warnings.push(format!(
                        "订阅供应商「{}」没有已启用的账号，请先登录或启用账号",
                        provider.name
                    ));
                }
            }
        }
        if provider.models.is_empty() && provider.model_map.is_empty() {
            warnings.push(format!("供应商「{}」未选择任何模型", provider.name));
        }
    }

    let endpoints: Vec<_> = cfg
        .providers
        .iter()
        .filter(|provider| provider.enabled)
        .map(|provider| provider.to_endpoint())
        .collect();
    for group in cfg.route_groups.iter().filter(|group| group.enabled) {
        if agentx_core::routing::select_group_candidates(&endpoints, &group.candidates).is_empty() {
            warnings.push(format!(
                "路由组「{}」没有可用候选，请检查候选供应商是否已启用",
                group.name.trim()
            ));
        }
    }

    let delisted = state.active_delisted_models();
    if !delisted.is_empty() {
        let names: Vec<String> = delisted
            .iter()
            .map(|entry| {
                let provider_name = if entry.provider_name.trim().is_empty() {
                    entry.provider_id.as_str()
                } else {
                    entry.provider_name.trim()
                };
                format!("{provider_name} / {}", entry.upstream_model)
            })
            .collect();
        warnings.push(format!(
            "{} 个模型因上游提示不存在或已废弃被临时下架：{}（可在网关页恢复或等待自动恢复）",
            delisted.len(),
            names.join("、")
        ));
    }

    let expired_keys: Vec<&str> = cfg
        .gateway
        .keys
        .iter()
        .filter(|key| key.enabled && key.is_expired(now))
        .map(|key| key.name.trim())
        .collect();
    if !expired_keys.is_empty() {
        warnings.push(format!(
            "{} 个启用的网关密钥已过期：{}",
            expired_keys.len(),
            expired_keys.join("、")
        ));
    }

    let agent_result = {
        let ctx = super::agents::agent_context(&state, &cfg).await;
        tokio::task::spawn_blocking(move || agentx_agents::list_agents(&ctx))
            .await
            .unwrap_or_default()
    };
    let connected_agents = agent_result
        .iter()
        .filter(|agent| agent.connected)
        .count();

    let model_count = super::enabled_models_with_plugins(&state, &cfg)
        .await
        .len();
    let enabled_providers = cfg.providers.iter().filter(|p| p.enabled).count();
    let enabled_groups = cfg.route_groups.iter().filter(|g| g.enabled).count();
    let (bind, port) = runtime
        .map(|runtime| (runtime.bind, runtime.port))
        .unwrap_or((cfg.gateway.bind.clone(), cfg.gateway.port));

    Json(json!({
        "status": if warnings.is_empty() { "ok" } else { "warn" },
        "checkedAtMs": now,
        "gateway": { "bind": bind, "port": port, "running": state.runtime_snapshot().await.is_some() },
        "providers": {
            "total": cfg.providers.len(),
            "enabled": enabled_providers,
            "models": model_count,
        },
        "routeGroups": { "total": cfg.route_groups.len(), "enabled": enabled_groups },
        "gatewayKeys": {
            "total": cfg.gateway.keys.len(),
            "expired": expired_keys.len(),
        },
        "agents": { "total": agent_result.len(), "connected": connected_agents },
        "security": { "enabled": cfg.security.enabled },
        "delistedModels": { "count": delisted.len() },
        "warnings": warnings,
    }))
}
