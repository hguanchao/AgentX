use std::net::IpAddr;

use agentx_config::{AppConfig, CloseBehavior, PreferencesConfig, ProxyMode, ReduceMotionMode};
use axum::extract::State;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::AppState;

pub(super) async fn get_settings(State(state): State<AppState>) -> Json<Value> {
    let cfg = state.config_snapshot().await;
    settings_json(&state, &cfg).await
}

pub(super) async fn get_preferences(State(state): State<AppState>) -> Json<PreferencesConfig> {
    Json(state.config_snapshot().await.preferences)
}

async fn settings_json(state: &AppState, cfg: &AppConfig) -> Json<Value> {
    let data_dir = state
        .inner
        .usage_store
        .path()
        .parent()
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_default();
    let runtime = state.runtime_snapshot().await;
    let (runtime_bind, runtime_port, restart_required) = match runtime {
        Some(r) => {
            let same_bind = cfg
                .gateway
                .bind
                .parse::<IpAddr>()
                .ok()
                .zip(r.bind.parse::<IpAddr>().ok())
                .is_some_and(|(a, b)| a == b)
                || cfg.gateway.bind == r.bind;
            let pending = !same_bind || r.port != cfg.gateway.port;
            (r.bind, r.port, pending)
        }
        None => (cfg.gateway.bind.clone(), cfg.gateway.port, false),
    };
    Json(json!({
        "bind": cfg.gateway.bind,
        "port": cfg.gateway.port,
        "requestTimeoutSecs": cfg.gateway.request_timeout_secs,
        "apiKey": cfg.gateway.api_key.clone().unwrap_or_default(),
        "configPath": state.inner.config_store.path().to_string_lossy(),
        "dataDir": data_dir,
        "runtimeBind": runtime_bind,
        "runtimePort": runtime_port,
        "restartRequired": restart_required,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PreferencesUpdate {
    close_behavior: Option<CloseBehavior>,
    start_minimized: Option<bool>,
    toast_duration_ms: Option<u32>,
    sticky_error_toasts: Option<bool>,
    disabled_session_sources: Option<Vec<String>>,
    ui_scale: Option<u32>,
    reduce_motion: Option<ReduceMotionMode>,
    proxy_mode: Option<ProxyMode>,
    proxy_url: Option<String>,
}

const SESSION_SOURCES: [&str; 4] = ["codex", "claude-code", "qoder", "qoder-cn"];

fn valid_proxy_url(raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h") && url.host_str().is_some()
}

pub(super) async fn update_preferences(
    State(state): State<AppState>,
    Json(input): Json<PreferencesUpdate>,
) -> Result<Json<PreferencesConfig>, ApiError> {
    let current = state.config_snapshot().await;
    let mut next = current.clone();

    if let Some(behavior) = input.close_behavior {
        next.preferences.close_behavior = behavior;
    }
    if let Some(start_minimized) = input.start_minimized {
        next.preferences.start_minimized = start_minimized;
    }
    if let Some(duration) = input.toast_duration_ms {
        if !(1500..=15000).contains(&duration) {
            return Err(ApiError::bad_request("提示停留时长需为 1500–15000 毫秒"));
        }
        next.preferences.toast_duration_ms = duration;
    }
    if let Some(sticky) = input.sticky_error_toasts {
        next.preferences.sticky_error_toasts = sticky;
    }
    if let Some(sources) = input.disabled_session_sources {
        let mut cleaned: Vec<String> = Vec::new();
        for raw in sources {
            let id = raw.trim();
            if SESSION_SOURCES.contains(&id) && !cleaned.iter().any(|item| item == id) {
                cleaned.push(id.to_string());
            }
        }
        next.preferences.disabled_session_sources = cleaned;
    }
    if let Some(scale) = input.ui_scale {
        if !matches!(scale, 90 | 100 | 110 | 125) {
            return Err(ApiError::bad_request("界面缩放仅支持 90/100/110/125"));
        }
        next.preferences.ui_scale = scale;
    }
    if let Some(reduce_motion) = input.reduce_motion {
        next.preferences.reduce_motion = reduce_motion;
    }
    if let Some(proxy_url) = input.proxy_url {
        let trimmed = proxy_url.trim();
        if trimmed.len() > 2048 || trimmed.chars().any(char::is_control) {
            return Err(ApiError::bad_request("代理地址格式无效"));
        }
        next.preferences.proxy_url = trimmed.to_string();
    }
    if let Some(proxy_mode) = input.proxy_mode {
        next.preferences.proxy_mode = proxy_mode;
    }
    let proxy_url = next.preferences.proxy_url.trim();
    if next.preferences.proxy_mode == ProxyMode::Manual {
        if proxy_url.is_empty() {
            return Err(ApiError::bad_request("代理地址不能为空"));
        }
        if !valid_proxy_url(proxy_url) {
            return Err(ApiError::bad_request(
                "仅支持 http、https、socks5、socks5h 地址",
            ));
        }
    }

    if next != current {
        state.persist_config(next.clone()).await?;
    }
    Ok(Json(next.preferences))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SettingsUpdate {
    bind: Option<String>,
    port: Option<i64>,
    request_timeout_secs: Option<i64>,
    api_key: Option<String>,
}

pub(super) async fn update_settings(
    State(state): State<AppState>,
    Json(input): Json<SettingsUpdate>,
) -> Result<Json<Value>, ApiError> {
    let current = state.config_snapshot().await;
    let mut next = current.clone();

    if let Some(raw_bind) = input.bind {
        let trimmed = raw_bind.trim();
        let parsed: IpAddr = trimmed
            .parse()
            .map_err(|_| ApiError::bad_request("监听地址需为 127.0.0.1 或 ::1"))?;
        if !parsed.is_loopback() {
            return Err(ApiError::bad_request("监听地址仅支持 127.0.0.1 或 ::1"));
        }
        next.gateway.bind = parsed.to_string();
    }

    if let Some(port) = input.port {
        if !(1024..=65535).contains(&port) {
            return Err(ApiError::bad_request("端口需为 1024–65535 的整数"));
        }
        next.gateway.port = port as u16;
    }

    if let Some(timeout) = input.request_timeout_secs {
        if !(5..=3600).contains(&timeout) {
            return Err(ApiError::bad_request("超时需为 5–3600 秒的整数"));
        }
        next.gateway.request_timeout_secs = timeout as u64;
    }

    if let Some(raw_key) = input.api_key {
        let key = raw_key.trim();
        let valid = (8..=128).contains(&key.len())
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
        if !valid {
            return Err(ApiError::bad_request(
                "API Key 需为 8–128 位字母、数字或 . _ -",
            ));
        }
        next.gateway.api_key = Some(key.to_string());
    }

    if next != current {
        state.persist_config(next.clone()).await?;
        if next.gateway.api_key != current.gateway.api_key {
            super::agents::resync_agents_after_key_rotation(&state, &current).await;
        }
    }
    Ok(settings_json(&state, &next).await)
}
