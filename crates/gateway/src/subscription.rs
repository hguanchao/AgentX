//! Subscription account management: OAuth sessions, account lifecycle, token
//! refresh and quota refresh. Tokens live only in the encrypted vault; provider
//! config and management APIs carry non-secret account metadata only.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentx_auth::{self, fetch_quota, AccountStatus, AuthError, SubscriptionKind, TokenGrant};
use agentx_config::{AccountConfig, AuthMode, ProviderConfig, PublicAccount, PublicProvider};
use agentx_core::Protocol;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{delete, get, post};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::AppState;

pub(crate) type SessionMap = Arc<Mutex<HashMap<String, LoginSession>>>;

const REFRESH_SKEW_MS: i64 = 5 * 60 * 1000;
const SESSION_TTL_MS: i64 = 10 * 60 * 1000;
const CLAUDE_UA: &str = "claude-cli/2.1.0 (external, cli)";
const CODEX_UA: &str = "codex_cli_rs/0.100.0 (AgentX)";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum LoginState {
    Waiting,
    Done,
    Failed,
    Canceled,
}

#[derive(Debug, Clone)]
pub(crate) struct LoginSession {
    pub session_id: String,
    pub provider_id: String,
    pub kind: SubscriptionKind,
    pub account_id: Option<String>,
    pub state: LoginState,
    pub verification_url: Option<String>,
    pub user_code: Option<String>,
    pub interval_secs: Option<u64>,
    pub expires_at_ms: i64,
    pub code_verifier: Option<String>,
    pub oauth_state: Option<String>,
    pub device_auth_id: Option<String>,
    pub account: Option<PublicAccount>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LoginSessionView {
    pub session_id: String,
    pub provider_id: String,
    pub kind: SubscriptionKind,
    pub state: LoginState,
    pub verification_url: Option<String>,
    pub user_code: Option<String>,
    pub interval_secs: Option<u64>,
    pub expires_at_ms: i64,
    pub account: Option<PublicAccount>,
    pub error: Option<String>,
    pub instructions: String,
}

impl LoginSession {
    fn view(&self) -> LoginSessionView {
        let instructions = match self.kind {
            SubscriptionKind::ClaudeCode => {
                "在浏览器打开授权链接并登录 Claude 账号，复制页面显示的授权码，粘贴到下方完成绑定。"
            }
            SubscriptionKind::Codex => "在浏览器打开验证链接并输入设备码；完成后此窗口会自动更新。",
        };
        LoginSessionView {
            session_id: self.session_id.clone(),
            provider_id: self.provider_id.clone(),
            kind: self.kind,
            state: self.state,
            verification_url: self.verification_url.clone(),
            user_code: self.user_code.clone(),
            interval_secs: self.interval_secs,
            expires_at_ms: self.expires_at_ms,
            account: self.account.clone(),
            error: self.error.clone(),
            instructions: instructions.to_string(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartLoginInput {
    #[serde(default)]
    pub account_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartQuickLoginInput {
    pub kind: SubscriptionKind,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompleteLoginInput {
    pub code: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnabledInput {
    pub enabled: bool,
}

pub(crate) fn add_routes(router: axum::Router<AppState>) -> axum::Router<AppState> {
    router
        .route(
            "/api/providers/{provider_id}/accounts/login",
            post(start_login),
        )
        .route(
            "/api/providers/{provider_id}/accounts/login/{session_id}",
            get(get_login),
        )
        .route(
            "/api/providers/{provider_id}/accounts/login/{session_id}/complete",
            post(complete_login),
        )
        .route(
            "/api/providers/{provider_id}/accounts/login/{session_id}/cancel",
            post(cancel_login),
        )
        .route(
            "/api/providers/{provider_id}/accounts/{account_id}/enabled",
            axum::routing::patch(set_account_enabled),
        )
        .route(
            "/api/providers/{provider_id}/accounts/{account_id}/quota",
            post(refresh_account_quota),
        )
        .route(
            "/api/providers/{provider_id}/accounts/{account_id}",
            delete(delete_account),
        )
        // Quick login: starts without a provider; the provider is only created
        // (or reused) after the OAuth flow succeeds.
        .route("/api/subscription/login", post(start_quick_login))
        .route("/api/subscription/login/{session_id}", get(get_quick_login))
        .route(
            "/api/subscription/login/{session_id}/complete",
            post(complete_quick_login),
        )
        .route(
            "/api/subscription/login/{session_id}/cancel",
            post(cancel_quick_login),
        )
}

pub(crate) async fn start_login(
    State(state): State<AppState>,
    Path(provider_id): Path<String>,
    Json(input): Json<StartLoginInput>,
) -> Result<Json<LoginSessionView>, ApiError> {
    let cfg = state.config_snapshot().await;
    let provider = cfg
        .providers
        .iter()
        .find(|p| p.id == provider_id)
        .ok_or_else(|| ApiError::not_found("未找到供应商"))?;
    if provider.auth_mode != AuthMode::Subscription {
        return Err(ApiError::bad_request("该供应商未启用订阅账号认证"));
    }
    let kind = provider
        .subscription_kind
        .ok_or_else(|| ApiError::bad_request("请先保存供应商的订阅类型"))?;
    let account_id = input
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string);
    if let Some(account_id) = &account_id {
        let account = provider
            .accounts
            .iter()
            .find(|a| &a.id == account_id)
            .ok_or_else(|| ApiError::not_found("订阅账号不存在"))?;
        if account.kind != kind {
            return Err(ApiError::bad_request("订阅账号类型与供应商不一致"));
        }
    }
    let view = create_login_session(&state, provider_id, kind, account_id).await?;
    Ok(Json(view))
}

pub(crate) async fn start_quick_login(
    State(state): State<AppState>,
    Json(input): Json<StartQuickLoginInput>,
) -> Result<Json<LoginSessionView>, ApiError> {
    let view = create_login_session(&state, String::new(), input.kind, None).await?;
    Ok(Json(view))
}

async fn create_login_session(
    state: &AppState,
    provider_id: String,
    kind: SubscriptionKind,
    account_id: Option<String>,
) -> Result<LoginSessionView, ApiError> {
    prune_sessions(state);

    let session_id = format!("login_{}", uuid::Uuid::new_v4().simple());
    let now = agentx_auth::now_ms();
    let mut session = LoginSession {
        session_id: session_id.clone(),
        provider_id,
        kind,
        account_id,
        state: LoginState::Waiting,
        verification_url: None,
        user_code: None,
        interval_secs: None,
        expires_at_ms: now + SESSION_TTL_MS,
        code_verifier: None,
        oauth_state: None,
        device_auth_id: None,
        account: None,
        error: None,
    };

    match kind {
        SubscriptionKind::ClaudeCode => {
            let pkce =
                agentx_auth::generate_pkce().map_err(|e| ApiError::internal(e.to_string()))?;
            session.verification_url = Some(
                agentx_auth::claude_authorize_url(&state.inner.auth_endpoints, &pkce)
                    .map_err(|e| ApiError::internal(e.to_string()))?,
            );
            session.code_verifier = Some(pkce.verifier);
            session.oauth_state = Some(pkce.state);
        }
        SubscriptionKind::Codex => {
            let device =
                agentx_auth::codex_start_device(&state.inner.http, &state.inner.auth_endpoints)
                    .await
                    .map_err(|e| ApiError::bad_request(e.to_string()))?;
            session.verification_url = Some(device.verification_url);
            session.user_code = Some(device.user_code);
            session.interval_secs = Some(device.interval_secs);
            session.expires_at_ms = now.saturating_add(
                i64::try_from(device.expires_in_secs)
                    .unwrap_or(900)
                    .saturating_mul(1000),
            );
            session.device_auth_id = Some(device.device_auth_id);
        }
    }

    let view = session.view();
    let sessions = state.inner.login_sessions.clone();
    sessions
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(session_id.clone(), session);

    if kind == SubscriptionKind::Codex {
        let poll_state = state.clone();
        let poll_session_id = session_id;
        tokio::spawn(async move {
            poll_codex_login(poll_state, poll_session_id).await;
        });
    }
    Ok(view)
}

pub(crate) async fn get_login(
    State(state): State<AppState>,
    Path((provider_id, session_id)): Path<(String, String)>,
) -> Result<Json<LoginSessionView>, ApiError> {
    let mut sessions = state
        .inner
        .login_sessions
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let session = sessions
        .get_mut(&session_id)
        .filter(|session| session.provider_id == provider_id)
        .ok_or_else(|| ApiError::not_found("登录会话不存在或已过期"))?;
    expire_session_if_needed(session);
    Ok(Json(session.view()))
}

pub(crate) async fn get_quick_login(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
) -> Result<Json<LoginSessionView>, ApiError> {
    let mut sessions = state
        .inner
        .login_sessions
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let session = sessions
        .get_mut(&session_id)
        .ok_or_else(|| ApiError::not_found("登录会话不存在或已过期"))?;
    expire_session_if_needed(session);
    Ok(Json(session.view()))
}

pub(crate) async fn complete_login(
    State(state): State<AppState>,
    Path((provider_id, session_id)): Path<(String, String)>,
    Json(input): Json<CompleteLoginInput>,
) -> Result<Json<LoginSessionView>, ApiError> {
    complete_claude_session(&state, &session_id, Some(&provider_id), &input.code)
        .await
        .map(Json)
}

pub(crate) async fn complete_quick_login(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
    Json(input): Json<CompleteLoginInput>,
) -> Result<Json<LoginSessionView>, ApiError> {
    complete_claude_session(&state, &session_id, None, &input.code)
        .await
        .map(Json)
}

async fn complete_claude_session(
    state: &AppState,
    session_id: &str,
    expected_provider_id: Option<&str>,
    code: &str,
) -> Result<LoginSessionView, ApiError> {
    let (kind, provider_id, account_id, verifier, oauth_state, expires_at) = {
        let mut sessions = state
            .inner
            .login_sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let session = sessions
            .get_mut(session_id)
            .filter(|session| expected_provider_id.is_none_or(|pid| session.provider_id == pid))
            .ok_or_else(|| ApiError::not_found("登录会话不存在或已过期"))?;
        expire_session_if_needed(session);
        if session.state != LoginState::Waiting {
            return Err(ApiError::bad_request("登录会话已结束，请重新发起登录"));
        }
        if session.kind != SubscriptionKind::ClaudeCode {
            return Err(ApiError::bad_request("该登录方式无需手动提交授权码"));
        }
        (
            session.kind,
            if session.provider_id.is_empty() {
                None
            } else {
                Some(session.provider_id.clone())
            },
            session.account_id.clone(),
            session.code_verifier.clone().unwrap_or_default(),
            session.oauth_state.clone().unwrap_or_default(),
            session.expires_at_ms,
        )
    };
    if agentx_auth::now_ms() > expires_at {
        return Err(ApiError::bad_request("登录会话已过期，请重新发起登录"));
    }
    if verifier.is_empty() {
        return Err(ApiError::bad_request("登录会话信息不完整，请重新发起登录"));
    }
    let grant = agentx_auth::exchange_claude_code(
        &state.inner.http,
        &state.inner.auth_endpoints,
        &verifier,
        &oauth_state,
        code,
    )
    .await
    .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let (resolved_provider_id, account) = complete_account_binding(
        state,
        provider_id.as_deref(),
        kind,
        account_id.as_deref(),
        grant,
    )
    .await
    .map_err(ApiError::internal)?;

    let view = {
        let mut sessions = state
            .inner
            .login_sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(session) = sessions.get_mut(session_id) {
            session.state = LoginState::Done;
            session.provider_id = resolved_provider_id;
            session.account = Some(account);
            session.error = None;
            session.view()
        } else {
            return Err(ApiError::not_found("登录会话不存在或已过期"));
        }
    };
    Ok(view)
}

pub(crate) async fn cancel_login(
    State(state): State<AppState>,
    Path((provider_id, session_id)): Path<(String, String)>,
) -> Result<Json<LoginSessionView>, ApiError> {
    let mut sessions = state
        .inner
        .login_sessions
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let session = sessions
        .get_mut(&session_id)
        .filter(|session| session.provider_id == provider_id)
        .ok_or_else(|| ApiError::not_found("登录会话不存在或已过期"))?;
    if session.state == LoginState::Waiting {
        session.state = LoginState::Canceled;
    }
    Ok(Json(session.view()))
}

pub(crate) async fn cancel_quick_login(
    State(state): State<AppState>,
    Path(session_id): Path<String>,
) -> Result<Json<LoginSessionView>, ApiError> {
    let mut sessions = state
        .inner
        .login_sessions
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let session = sessions
        .get_mut(&session_id)
        .ok_or_else(|| ApiError::not_found("登录会话不存在或已过期"))?;
    if session.state == LoginState::Waiting {
        session.state = LoginState::Canceled;
    }
    Ok(Json(session.view()))
}

pub(crate) async fn set_account_enabled(
    State(state): State<AppState>,
    Path((provider_id, account_id)): Path<(String, String)>,
    Json(input): Json<EnabledInput>,
) -> Result<Json<PublicProvider>, ApiError> {
    let mut cfg = state.config_snapshot().await;
    let provider = cfg
        .providers
        .iter_mut()
        .find(|p| p.id == provider_id)
        .ok_or_else(|| ApiError::not_found("未找到供应商"))?;
    let account = provider
        .accounts
        .iter_mut()
        .find(|a| a.id == account_id)
        .ok_or_else(|| ApiError::not_found("订阅账号不存在"))?;
    account.enabled = input.enabled;
    account.updated_at_ms = agentx_auth::now_ms();
    let public = provider.to_public();
    state.persist_config(cfg).await?;
    Ok(Json(public))
}

pub(crate) async fn delete_account(
    State(state): State<AppState>,
    Path((provider_id, account_id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let mut cfg = state.config_snapshot().await;
    let provider = cfg
        .providers
        .iter_mut()
        .find(|p| p.id == provider_id)
        .ok_or_else(|| ApiError::not_found("未找到供应商"))?;
    let before = provider.accounts.len();
    provider.accounts.retain(|account| account.id != account_id);
    if provider.accounts.len() == before {
        return Err(ApiError::not_found("订阅账号不存在"));
    }
    state.persist_config(cfg).await?;
    if let Err(err) = state.inner.vault.remove(&account_id) {
        tracing::warn!(%err, account = %account_id, "failed to remove credential after account deletion");
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub(crate) async fn refresh_account_quota(
    State(state): State<AppState>,
    Path((provider_id, account_id)): Path<(String, String)>,
) -> Result<Json<PublicAccount>, ApiError> {
    let cfg = state.config_snapshot().await;
    let provider = cfg
        .providers
        .iter()
        .find(|p| p.id == provider_id)
        .ok_or_else(|| ApiError::not_found("未找到供应商"))?;
    let account = provider
        .accounts
        .iter()
        .find(|a| a.id == account_id)
        .ok_or_else(|| ApiError::not_found("订阅账号不存在"))?;
    let kind = account.kind;

    ensure_access_token(&state, &provider_id, &account_id, None)
        .await
        .map_err(ApiError::bad_request)?;
    let mut tokens = state
        .inner
        .vault
        .get(&account_id)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::bad_request("账号凭据缺失，请重新登录"))?;

    let mut result = fetch_quota(
        &state.inner.http,
        &state.inner.auth_endpoints,
        kind,
        &tokens,
    )
    .await;
    if let Err(err) = &result {
        if matches!(err.http_status(), Some(401))
            && ensure_access_token(
                &state,
                &provider_id,
                &account_id,
                Some(&tokens.access_token),
            )
            .await
            .is_ok()
        {
            if let Some(fresh) = state
                .inner
                .vault
                .get(&account_id)
                .map_err(|e| ApiError::internal(e.to_string()))?
            {
                tokens = fresh;
                result = fetch_quota(
                    &state.inner.http,
                    &state.inner.auth_endpoints,
                    kind,
                    &tokens,
                )
                .await;
            }
        }
    }

    let quota = match result {
        Ok(quota) => quota,
        Err(err) => {
            record_auth_error(&state, &provider_id, &account_id, &err, false).await;
            return Err(ApiError::bad_request(err.to_string()));
        }
    };

    let mut cfg = state.config_snapshot().await;
    let Some(provider) = cfg.providers.iter_mut().find(|p| p.id == provider_id) else {
        return Err(ApiError::not_found("未找到供应商"));
    };
    let Some(account) = provider.accounts.iter_mut().find(|a| a.id == account_id) else {
        return Err(ApiError::not_found("订阅账号不存在"));
    };
    account.quota = Some(quota.clone());
    if quota.plan.is_some() {
        account.plan = quota.plan.clone();
    }
    account.status = AccountStatus::Active;
    account.last_error = None;
    account.updated_at_ms = agentx_auth::now_ms();
    let public = account.to_public();
    state.persist_config(cfg).await?;
    Ok(Json(public))
}

/// Removes vault entries for every account of a provider being deleted.
pub(crate) fn remove_provider_credentials(state: &AppState, provider: &ProviderConfig) {
    for account in &provider.accounts {
        if let Err(err) = state.inner.vault.remove(&account.id) {
            tracing::warn!(%err, account = %account.id, "failed to remove provider account credential");
        }
    }
}

async fn poll_codex_login(state: AppState, session_id: String) {
    let mut misses = 0u32;
    let mut delay_secs = 0u64;
    loop {
        let snapshot = {
            let sessions = state
                .inner
                .login_sessions
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(session) = sessions.get(&session_id) else {
                return;
            };
            if session.state != LoginState::Waiting {
                return;
            }
            if agentx_auth::now_ms() > session.expires_at_ms {
                drop(sessions);
                fail_session(&state, &session_id, "验证码已过期，请重新开始登录".into());
                return;
            }
            if delay_secs == 0 {
                delay_secs = session.interval_secs.unwrap_or(5);
            }
            Some((
                session.provider_id.clone(),
                session.kind,
                session.account_id.clone(),
                session.device_auth_id.clone().unwrap_or_default(),
                session.user_code.clone().unwrap_or_default(),
            ))
        };
        let Some((provider_id, kind, account_id, device_auth_id, user_code)) = snapshot else {
            return;
        };
        let wait = if delay_secs == 0 {
            Duration::from_millis(200)
        } else {
            Duration::from_secs(delay_secs)
        };
        tokio::time::sleep(wait).await;
        if !session_waiting(&state, &session_id) {
            return;
        }
        match agentx_auth::codex_poll_device(
            &state.inner.http,
            &state.inner.auth_endpoints,
            &device_auth_id,
            &user_code,
        )
        .await
        {
            Ok(None) => {
                misses = 0;
            }
            Ok(Some(authz)) => {
                match agentx_auth::codex_exchange_code(
                    &state.inner.http,
                    &state.inner.auth_endpoints,
                    &authz.code,
                    &authz.verifier,
                )
                .await
                {
                    Ok(grant) => {
                        let provider_opt = if provider_id.is_empty() {
                            None
                        } else {
                            Some(provider_id.as_str())
                        };
                        match complete_account_binding(
                            &state,
                            provider_opt,
                            kind,
                            account_id.as_deref(),
                            grant,
                        )
                        .await
                        {
                            Ok((resolved_provider_id, account)) => {
                                succeed_session(&state, &session_id, resolved_provider_id, account);
                            }
                            Err(err) => fail_session(&state, &session_id, err),
                        }
                    }
                    Err(err) => fail_session(&state, &session_id, err.to_string()),
                }
                return;
            }
            Err(err) => {
                let fatal = err.http_status().is_some_and(|status| {
                    (400..500).contains(&status) && status != 408 && status != 429
                });
                if fatal {
                    fail_session(&state, &session_id, err.to_string());
                    return;
                }
                misses += 1;
                if misses >= 5 {
                    fail_session(&state, &session_id, format!("多次查询授权状态失败：{err}"));
                    return;
                }
            }
        }
    }
}

fn session_waiting(state: &AppState, session_id: &str) -> bool {
    let sessions = state
        .inner
        .login_sessions
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    sessions
        .get(session_id)
        .is_some_and(|session| session.state == LoginState::Waiting)
}

fn succeed_session(
    state: &AppState,
    session_id: &str,
    provider_id: String,
    account: PublicAccount,
) {
    let mut sessions = state
        .inner
        .login_sessions
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(session) = sessions.get_mut(session_id) {
        if session.state == LoginState::Waiting {
            session.state = LoginState::Done;
            session.provider_id = provider_id;
            session.account = Some(account);
            session.error = None;
        }
    }
}

fn fail_session(state: &AppState, session_id: &str, error: String) {
    let mut sessions = state
        .inner
        .login_sessions
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(session) = sessions.get_mut(session_id) {
        if session.state == LoginState::Waiting {
            session.state = LoginState::Failed;
            session.error = Some(error);
        }
    }
}

fn expire_session_if_needed(session: &mut LoginSession) {
    if session.state == LoginState::Waiting && agentx_auth::now_ms() > session.expires_at_ms {
        session.state = LoginState::Failed;
        session.error = Some("登录已超时，请重新开始".into());
    }
}

fn prune_sessions(state: &AppState) {
    let now = agentx_auth::now_ms();
    let mut sessions = state
        .inner
        .login_sessions
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    sessions.retain(|_, session| session.expires_at_ms.saturating_add(300_000) > now);
}

struct QuickProviderPreset {
    id: &'static str,
    name: &'static str,
    protocol: Protocol,
    base_url: &'static str,
    accent: &'static str,
}

fn quick_provider_preset(kind: SubscriptionKind) -> QuickProviderPreset {
    match kind {
        SubscriptionKind::ClaudeCode => QuickProviderPreset {
            id: "claude-code",
            name: "Claude Code 订阅",
            protocol: Protocol::Anthropic,
            base_url: "https://api.anthropic.com",
            accent: "#D97757",
        },
        SubscriptionKind::Codex => QuickProviderPreset {
            id: "codex",
            name: "Codex 订阅",
            protocol: Protocol::Responses,
            base_url: "https://chatgpt.com/backend-api/codex",
            accent: "#10A37F",
        },
    }
}

fn unique_provider_id(providers: &[ProviderConfig], base: &str) -> String {
    if !providers.iter().any(|p| p.id == base) {
        return base.to_string();
    }
    (2u32..)
        .map(|n| format!("{base}-{n}"))
        .find(|candidate| !providers.iter().any(|p| &p.id == candidate))
        .unwrap_or_else(|| format!("{base}-{}", uuid::Uuid::new_v4().simple()))
}

/// Persists the new account metadata and stores tokens in the encrypted vault.
///
/// When `provider_id` is `None` (quick login), an existing subscription provider
/// of the same kind is reused, or a default provider is created only now that
/// authorization has succeeded.
async fn complete_account_binding(
    state: &AppState,
    provider_id: Option<&str>,
    kind: SubscriptionKind,
    existing_account_id: Option<&str>,
    grant: TokenGrant,
) -> Result<(String, PublicAccount), String> {
    let mut cfg = state.config_snapshot().await;
    let provider_id = match provider_id {
        Some(provider_id) => {
            let provider = cfg
                .providers
                .iter()
                .find(|p| p.id == provider_id)
                .ok_or_else(|| "未找到供应商".to_string())?;
            if provider.auth_mode != AuthMode::Subscription {
                return Err("该供应商未启用订阅账号认证".into());
            }
            if provider.subscription_kind != Some(kind) {
                return Err("订阅账号类型与供应商不一致".into());
            }
            if let Some(account_id) = existing_account_id {
                if !provider.accounts.iter().any(|a| a.id == account_id) {
                    return Err("要重新登录的订阅账号不存在".into());
                }
            }
            provider_id.to_string()
        }
        None => {
            if existing_account_id.is_some() {
                return Err("快捷登录不能用于重新绑定已有账号".into());
            }
            if let Some(existing) = cfg.providers.iter().find(|p| {
                p.auth_mode == AuthMode::Subscription && p.subscription_kind == Some(kind)
            }) {
                existing.id.clone()
            } else {
                let preset = quick_provider_preset(kind);
                let id = unique_provider_id(&cfg.providers, preset.id);
                cfg.providers.push(ProviderConfig {
                    id: id.clone(),
                    name: preset.name.to_string(),
                    protocol: preset.protocol,
                    base_url: preset.base_url.to_string(),
                    base_urls: HashMap::new(),
                    auth_mode: AuthMode::Subscription,
                    subscription_kind: Some(kind),
                    api_keys: Vec::new(),
                    accounts: Vec::new(),
                    models: Vec::new(),
                    available_models: Vec::new(),
                    model_map: HashMap::new(),
                    model_settings: HashMap::new(),
                    enabled: true,
                    accent: preset.accent.to_string(),
                    headers: HashMap::new(),
                    extra_body: HashMap::new(),
                    client_identity: agentx_core::ClientIdentity::Passthrough,
                });
                id
            }
        }
    };

    let account_id = existing_account_id
        .map(str::to_string)
        .unwrap_or_else(|| format!("acct_{}", uuid::Uuid::new_v4().simple()));
    let now = agentx_auth::now_ms();
    let email = grant
        .identity
        .email
        .clone()
        .filter(|value| !value.trim().is_empty());
    let plan = grant
        .identity
        .plan
        .clone()
        .or_else(|| grant.tokens.plan.clone())
        .filter(|value| !value.trim().is_empty());
    let mut tokens = grant.tokens;
    if tokens.plan.is_none() {
        tokens.plan = plan.clone();
    }
    if tokens.account_id.is_none() {
        tokens.account_id = grant.identity.account_id.clone();
    }
    let previous_tokens = if existing_account_id.is_some() {
        state
            .inner
            .vault
            .get(&account_id)
            .map_err(|err| err.to_string())?
    } else {
        None
    };
    state
        .inner
        .vault
        .put(&account_id, tokens.clone())
        .map_err(|err| err.to_string())?;

    let Some(provider) = cfg.providers.iter_mut().find(|p| p.id == provider_id) else {
        let _ = rollback_vault(state, &account_id, previous_tokens.as_ref());
        return Err("未找到供应商".to_string());
    };
    let account = if let Some(existing) = provider
        .accounts
        .iter_mut()
        .find(|account| account.id == account_id)
    {
        if let Some(email) = email.clone() {
            existing.label = email.clone();
            existing.email = Some(email);
        }
        if let Some(plan) = plan.clone() {
            existing.plan = Some(plan);
        }
        existing.status = AccountStatus::Active;
        existing.last_error = None;
        existing.expires_at_ms = tokens.expires_at_ms;
        existing.quota = None;
        existing.updated_at_ms = now;
        existing.to_public()
    } else {
        let label = email
            .clone()
            .unwrap_or_else(|| format!("{} 账号", kind.label()));
        let account = AccountConfig {
            id: account_id.clone(),
            kind,
            label,
            email,
            plan,
            enabled: true,
            status: AccountStatus::Active,
            expires_at_ms: tokens.expires_at_ms,
            last_error: None,
            quota: None,
            created_at_ms: now,
            updated_at_ms: now,
        };
        let public = account.to_public();
        provider.accounts.push(account);
        public
    };

    if let Err(err) = state.persist_config(cfg).await {
        if let Err(rollback_err) = rollback_vault(state, &account_id, previous_tokens.as_ref()) {
            tracing::warn!(%rollback_err, "failed to roll back newly stored credential");
        }
        return Err(err.to_string());
    }
    Ok((provider_id, account))
}

fn rollback_vault(
    state: &AppState,
    account_id: &str,
    previous: Option<&agentx_auth::AccountTokens>,
) -> Result<(), agentx_auth::AuthError> {
    match previous {
        Some(tokens) => state.inner.vault.put(account_id, tokens.clone()),
        None => state.inner.vault.remove(account_id),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedToken {
    pub access_token: String,
    pub account_id: Option<String>,
}

/// Returns a usable access token, refreshing and persisting it under a per-account
/// lock. When `stale_token` is given (after a 401), another caller may already
/// have rotated the token, so the fresh token is reused instead of refreshing twice.
pub(crate) async fn ensure_access_token(
    state: &AppState,
    provider_id: &str,
    account_id: &str,
    stale_token: Option<&str>,
) -> Result<PreparedToken, String> {
    let cfg = state.config_snapshot().await;
    let provider = cfg
        .providers
        .iter()
        .find(|p| p.id == provider_id)
        .ok_or_else(|| "未找到供应商".to_string())?;
    let kind_opt = provider
        .accounts
        .iter()
        .find(|a| a.id == account_id)
        .map(|a| a.kind);
    let Some(kind) = kind_opt else {
        return Err("订阅账号不存在".into());
    };

    let lock = state.account_refresh_lock(account_id);
    let _guard = lock.lock().await;

    let Some(tokens) = state
        .inner
        .vault
        .get(account_id)
        .map_err(|err| err.to_string())?
    else {
        record_account_failure(
            state,
            provider_id,
            account_id,
            AccountStatus::NeedsReauth,
            "账号凭据缺失，请重新登录",
        )
        .await;
        return Err("账号凭据缺失，请重新登录".into());
    };

    let now = agentx_auth::now_ms();
    let needs_refresh = match stale_token {
        Some(stale) => tokens.access_token == stale,
        None => tokens.access_token.is_empty() || tokens.expires_at_ms <= now + REFRESH_SKEW_MS,
    };
    if !needs_refresh {
        return Ok(PreparedToken {
            access_token: tokens.access_token,
            account_id: tokens.account_id,
        });
    }
    if tokens.refresh_token.trim().is_empty() {
        record_account_failure(
            state,
            provider_id,
            account_id,
            AccountStatus::NeedsReauth,
            "登录已过期，请重新登录",
        )
        .await;
        return Err("登录已过期，请重新登录".into());
    }

    match agentx_auth::refresh_token(
        &state.inner.http,
        &state.inner.auth_endpoints,
        kind,
        &tokens,
    )
    .await
    {
        Ok(fresh) => {
            if let Err(err) = state.inner.vault.put(account_id, fresh.clone()) {
                tracing::warn!(%err, account = %account_id, "failed to store refreshed token");
                return Err(err.to_string());
            }
            save_refreshed_metadata(state, provider_id, account_id, &fresh).await;
            Ok(PreparedToken {
                access_token: fresh.access_token,
                account_id: fresh.account_id,
            })
        }
        Err(err) => {
            record_auth_error(state, provider_id, account_id, &err, true).await;
            Err(err.to_string())
        }
    }
}

pub(crate) fn subscription_request_headers(
    kind: SubscriptionKind,
    token: &PreparedToken,
    extra: &HashMap<String, String>,
) -> Vec<(String, String)> {
    let mut headers: Vec<(String, String)> = match kind {
        SubscriptionKind::ClaudeCode => vec![
            (
                "Authorization".to_string(),
                format!("Bearer {}", token.access_token),
            ),
            ("anthropic-version".to_string(), "2023-06-01".to_string()),
            ("anthropic-beta".to_string(), "oauth-2025-04-20".to_string()),
            ("User-Agent".to_string(), CLAUDE_UA.to_string()),
        ],
        SubscriptionKind::Codex => {
            let mut headers = vec![
                (
                    "Authorization".to_string(),
                    format!("Bearer {}", token.access_token),
                ),
                ("originator".to_string(), "codex_cli_rs".to_string()),
                ("User-Agent".to_string(), CODEX_UA.to_string()),
            ];
            if let Some(account_id) = token.account_id.as_deref().filter(|s| !s.is_empty()) {
                headers.push(("chatgpt-account-id".to_string(), account_id.to_string()));
            }
            headers
        }
    };
    for (name, value) in extra {
        let trimmed_name = name.trim();
        if trimmed_name.is_empty() {
            continue;
        }
        headers.retain(|(existing, _)| !existing.eq_ignore_ascii_case(trimmed_name));
        headers.push((trimmed_name.to_string(), value.trim().to_string()));
    }
    headers
}

pub(crate) async fn mark_account_success(state: &AppState, provider_id: &str, account_id: &str) {
    let mut cfg = state.config_snapshot().await;
    let Some(account) = cfg
        .providers
        .iter_mut()
        .find(|p| p.id == provider_id)
        .and_then(|provider| provider.accounts.iter_mut().find(|a| a.id == account_id))
    else {
        return;
    };
    if account.status == AccountStatus::Active && account.last_error.is_none() {
        return;
    }
    account.status = AccountStatus::Active;
    account.last_error = None;
    account.updated_at_ms = agentx_auth::now_ms();
    if let Err(err) = state.persist_config(cfg).await {
        tracing::warn!(%err, "failed to update account status after success");
    }
}

pub(crate) async fn record_upstream_failure(
    state: &AppState,
    provider_id: &str,
    account_id: &str,
    status: Option<u16>,
    message: &str,
) {
    let account_status = match status {
        Some(401) | Some(403) => AccountStatus::NeedsReauth,
        Some(429) => AccountStatus::RateLimited,
        _ => AccountStatus::Error,
    };
    record_account_failure(state, provider_id, account_id, account_status, message).await;
}

async fn save_refreshed_metadata(
    state: &AppState,
    provider_id: &str,
    account_id: &str,
    tokens: &agentx_auth::AccountTokens,
) {
    let mut cfg = state.config_snapshot().await;
    let Some(account) = cfg
        .providers
        .iter_mut()
        .find(|p| p.id == provider_id)
        .and_then(|provider| provider.accounts.iter_mut().find(|a| a.id == account_id))
    else {
        return;
    };
    account.expires_at_ms = tokens.expires_at_ms;
    account.status = AccountStatus::Active;
    account.last_error = None;
    if let Some(plan) = tokens.plan.as_ref().filter(|plan| !plan.trim().is_empty()) {
        account.plan = Some(plan.clone());
    }
    account.updated_at_ms = agentx_auth::now_ms();
    if let Err(err) = state.persist_config(cfg).await {
        tracing::warn!(%err, "failed to persist refreshed account metadata");
    }
}

async fn record_auth_error(
    state: &AppState,
    provider_id: &str,
    account_id: &str,
    err: &AuthError,
    during_refresh: bool,
) {
    let status = match err.http_status() {
        Some(401) | Some(403) => AccountStatus::NeedsReauth,
        Some(400) if during_refresh => AccountStatus::NeedsReauth,
        Some(429) => AccountStatus::RateLimited,
        _ => AccountStatus::Error,
    };
    record_account_failure(state, provider_id, account_id, status, &err.to_string()).await;
}

async fn record_account_failure(
    state: &AppState,
    provider_id: &str,
    account_id: &str,
    status: AccountStatus,
    message: &str,
) {
    let mut cfg = state.config_snapshot().await;
    let Some(account) = cfg
        .providers
        .iter_mut()
        .find(|p| p.id == provider_id)
        .and_then(|provider| provider.accounts.iter_mut().find(|a| a.id == account_id))
    else {
        return;
    };
    account.status = status;
    account.last_error = Some(message.to_string());
    account.updated_at_ms = agentx_auth::now_ms();
    if let Err(err) = state.persist_config(cfg).await {
        tracing::warn!(%err, "failed to persist account failure status");
    }
}
