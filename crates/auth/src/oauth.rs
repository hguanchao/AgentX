//! OAuth 2.0 flows for Claude Code (PKCE + pasted code) and Codex (device code).

use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use reqwest::header::{ACCEPT, CONTENT_TYPE, USER_AGENT};
use reqwest::{Client, RequestBuilder};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use url::Url;

use crate::{now_ms, truncate, AuthError, SubscriptionKind};

pub const CLAUDE_CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
pub const CODEX_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const CLAUDE_SCOPES: &str = "user:inference user:profile";
const CLAUDE_UA: &str = "claude-cli/2.1.0 (external, cli)";
const CODEX_UA: &str = "codex_cli_rs/0.100.0 (AgentX)";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthEndpoints {
    pub claude_authorize_url: String,
    pub claude_token_url: String,
    pub claude_redirect_uri: String,
    pub claude_profile_url: String,
    pub claude_usage_url: String,
    pub codex_issuer: String,
    pub codex_usage_url: String,
}

impl Default for AuthEndpoints {
    fn default() -> Self {
        Self {
            claude_authorize_url: "https://claude.ai/oauth/authorize".into(),
            claude_token_url: "https://platform.claude.com/v1/oauth/token".into(),
            claude_redirect_uri: "https://platform.claude.com/oauth/code/callback".into(),
            claude_profile_url: "https://api.anthropic.com/api/oauth/profile".into(),
            claude_usage_url: "https://api.anthropic.com/api/oauth/usage".into(),
            codex_issuer: "https://auth.openai.com".into(),
            codex_usage_url: "https://chatgpt.com/backend-api/wham/usage".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountTokens {
    pub access_token: String,
    pub refresh_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    pub expires_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_type: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AccountIdentity {
    pub email: Option<String>,
    pub plan: Option<String>,
    pub account_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TokenGrant {
    pub tokens: AccountTokens,
    pub identity: AccountIdentity,
}

#[derive(Debug, Clone)]
pub struct PkcePair {
    pub verifier: String,
    pub challenge: String,
    pub state: String,
}

#[derive(Debug, Clone)]
pub struct CodexDeviceStart {
    pub device_auth_id: String,
    pub user_code: String,
    pub verification_url: String,
    pub interval_secs: u64,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone)]
pub struct CodexDeviceAuthorization {
    pub code: String,
    pub verifier: String,
}

pub fn generate_pkce() -> Result<PkcePair, AuthError> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| AuthError::Message("无法生成 PKCE 随机数".into()))?;
    let verifier = URL_SAFE_NO_PAD.encode(bytes);
    let digest = Sha256::digest(verifier.as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(digest);
    // Claude Code's copy/paste flow uses the verifier as the OAuth state.
    let state = verifier.clone();
    Ok(PkcePair {
        verifier,
        challenge,
        state,
    })
}

pub fn claude_authorize_url(
    endpoints: &AuthEndpoints,
    pkce: &PkcePair,
) -> Result<String, AuthError> {
    let mut url = Url::parse(&endpoints.claude_authorize_url)
        .map_err(|err| AuthError::Message(format!("Claude 授权地址无效：{err}")))?;
    url.query_pairs_mut()
        .append_pair("code", "true")
        .append_pair("response_type", "code")
        .append_pair("client_id", CLAUDE_CLIENT_ID)
        .append_pair("redirect_uri", &endpoints.claude_redirect_uri)
        .append_pair("scope", CLAUDE_SCOPES)
        .append_pair("code_challenge", &pkce.challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &pkce.state);
    Ok(url.to_string())
}

/// Accepts a bare code, `code#state`, or the full hosted callback URL.
pub fn normalize_claude_code(
    raw: &str,
    expected_state: &str,
) -> Result<(String, String), AuthError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AuthError::Message("请输入授权码".into()));
    }
    let mut code = String::new();
    let mut state = String::new();

    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        if let Ok(url) = Url::parse(trimmed) {
            for (key, value) in url.query_pairs() {
                match key.as_ref() {
                    "code" => code = value.into_owned(),
                    "state" => state = value.into_owned(),
                    _ => {}
                }
            }
            if code.is_empty() {
                if let Some(fragment) = url.fragment() {
                    parse_code_state(fragment, &mut code, &mut state);
                }
            }
        }
    }
    if code.is_empty() {
        parse_code_state(trimmed, &mut code, &mut state);
    }
    if code.is_empty() {
        return Err(AuthError::Message("授权码格式不正确".into()));
    }
    if !state.is_empty() && !expected_state.is_empty() && state != expected_state {
        return Err(AuthError::Message(
            "授权状态不匹配，请重新发起登录后再粘贴".into(),
        ));
    }
    if state.is_empty() {
        state = expected_state.to_string();
    }
    Ok((code, state))
}

fn parse_code_state(raw: &str, code: &mut String, state: &mut String) {
    let trimmed = raw.trim();
    match trimmed.split_once('#') {
        Some((left, right)) => {
            *code = left.trim().to_string();
            if !right.trim().is_empty() {
                *state = right.trim().to_string();
            }
        }
        None => *code = trimmed.to_string(),
    }
}

pub async fn exchange_claude_code(
    client: &Client,
    endpoints: &AuthEndpoints,
    verifier: &str,
    expected_state: &str,
    raw_code: &str,
) -> Result<TokenGrant, AuthError> {
    let (code, state) = normalize_claude_code(raw_code, expected_state)?;
    let body = json!({
        "grant_type": "authorization_code",
        "code": code,
        "redirect_uri": endpoints.claude_redirect_uri,
        "client_id": CLAUDE_CLIENT_ID,
        "code_verifier": verifier,
        "state": state,
    });
    let request = client
        .post(&endpoints.claude_token_url)
        .header(USER_AGENT, CLAUDE_UA)
        .header(ACCEPT, "application/json")
        .header(CONTENT_TYPE, "application/json")
        .timeout(Duration::from_secs(20))
        .json(&body);
    let payload = send_json(request, "Claude 授权码兑换").await?;
    let (mut tokens, mut identity) = parse_claude_token_payload(&payload, None)?;
    if let Ok(profile) = fetch_claude_identity(client, endpoints, &tokens.access_token).await {
        merge_identity(&mut identity, profile);
    }
    apply_claude_identity(&mut tokens, &identity);
    Ok(TokenGrant { tokens, identity })
}

/// Best-effort profile lookup; failure never blocks sign-in.
pub async fn fetch_claude_identity(
    client: &Client,
    endpoints: &AuthEndpoints,
    access_token: &str,
) -> Result<AccountIdentity, AuthError> {
    if endpoints.claude_profile_url.trim().is_empty() {
        return Ok(AccountIdentity::default());
    }
    let request = client
        .get(&endpoints.claude_profile_url)
        .header(USER_AGENT, CLAUDE_UA)
        .header(ACCEPT, "application/json")
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("anthropic-version", "2023-06-01")
        .bearer_auth(access_token)
        .timeout(Duration::from_secs(6));
    let payload = send_json(request, "读取 Claude 账号资料").await?;
    Ok(parse_claude_profile(&payload))
}

fn parse_claude_profile(payload: &Value) -> AccountIdentity {
    let email = payload
        .pointer("/account/email_address")
        .or_else(|| payload.pointer("/account/email"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let plan = payload
        .pointer("/organization/plan_display_name")
        .or_else(|| payload.pointer("/organization/plan_type"))
        .or_else(|| payload.get("subscription_type"))
        .and_then(Value::as_str)
        .map(str::to_string);
    AccountIdentity {
        email,
        plan,
        account_id: None,
    }
}

pub async fn codex_start_device(
    client: &Client,
    endpoints: &AuthEndpoints,
) -> Result<CodexDeviceStart, AuthError> {
    let base = endpoints.codex_issuer.trim_end_matches('/');
    let request = codex_headers(
        client
            .post(format!("{base}/api/accounts/deviceauth/usercode"))
            .header(CONTENT_TYPE, "application/json")
            .timeout(Duration::from_secs(20))
            .json(&json!({ "client_id": CODEX_CLIENT_ID })),
    );
    let payload = match send_json(request, "申请 Codex 设备码").await {
        Ok(value) => value,
        Err(AuthError::Http { status: 404, .. }) => {
            return Err(AuthError::Message(
                "ChatGPT 当前未开放设备码登录，请在账号安全设置中允许后重试".into(),
            ));
        }
        Err(err) => return Err(err),
    };
    let device_auth_id = string_field(&payload, "device_auth_id")
        .ok_or_else(|| AuthError::Message("ChatGPT 未返回设备码 ID".into()))?;
    let user_code = string_field(&payload, "user_code")
        .or_else(|| string_field(&payload, "usercode"))
        .ok_or_else(|| AuthError::Message("ChatGPT 未返回设备码".into()))?;
    let interval_secs = payload
        .get("interval")
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
        })
        .unwrap_or(5);
    let expires_in_secs = payload
        .get("expires_in")
        .and_then(Value::as_u64)
        .unwrap_or(900)
        .max(60);
    Ok(CodexDeviceStart {
        device_auth_id,
        user_code,
        verification_url: format!("{base}/codex/device"),
        interval_secs,
        expires_in_secs,
    })
}

/// Polls once; `Ok(None)` means the browser step has not completed yet.
pub async fn codex_poll_device(
    client: &Client,
    endpoints: &AuthEndpoints,
    device_auth_id: &str,
    user_code: &str,
) -> Result<Option<CodexDeviceAuthorization>, AuthError> {
    let base = endpoints.codex_issuer.trim_end_matches('/');
    let request = codex_headers(
        client
            .post(format!("{base}/api/accounts/deviceauth/token"))
            .header(CONTENT_TYPE, "application/json")
            .timeout(Duration::from_secs(15))
            .json(&json!({
                "device_auth_id": device_auth_id,
                "user_code": user_code,
            })),
    );
    let payload = match send_json(request, "查询 Codex 设备授权").await {
        Ok(value) => value,
        Err(AuthError::Http { status, .. }) if status == 403 || status == 404 => return Ok(None),
        Err(err) => return Err(err),
    };
    let code = string_field(&payload, "authorization_code")
        .ok_or_else(|| AuthError::Message("ChatGPT 授权完成但未返回授权码".into()))?;
    let verifier = string_field(&payload, "code_verifier")
        .ok_or_else(|| AuthError::Message("ChatGPT 授权完成但未返回 PKCE 校验串".into()))?;
    Ok(Some(CodexDeviceAuthorization { code, verifier }))
}

pub async fn codex_exchange_code(
    client: &Client,
    endpoints: &AuthEndpoints,
    code: &str,
    verifier: &str,
) -> Result<TokenGrant, AuthError> {
    let base = endpoints.codex_issuer.trim_end_matches('/');
    let form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "authorization_code")
        .append_pair("code", code)
        .append_pair("redirect_uri", &format!("{base}/deviceauth/callback"))
        .append_pair("client_id", CODEX_CLIENT_ID)
        .append_pair("code_verifier", verifier)
        .finish();
    let request = codex_headers(
        client
            .post(format!("{base}/oauth/token"))
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .timeout(Duration::from_secs(20))
            .body(form),
    );
    let payload = send_json(request, "ChatGPT 授权码兑换").await?;
    let (tokens, identity) = parse_codex_token_payload(&payload, None, None)?;
    if tokens.refresh_token.is_empty() {
        return Err(AuthError::Message("ChatGPT 未返回刷新令牌".into()));
    }
    Ok(TokenGrant { tokens, identity })
}

pub async fn refresh_token(
    client: &Client,
    endpoints: &AuthEndpoints,
    kind: SubscriptionKind,
    tokens: &AccountTokens,
) -> Result<AccountTokens, AuthError> {
    match kind {
        SubscriptionKind::ClaudeCode => refresh_claude(client, endpoints, tokens).await,
        SubscriptionKind::Codex => refresh_codex(client, endpoints, tokens).await,
    }
}

async fn refresh_claude(
    client: &Client,
    endpoints: &AuthEndpoints,
    tokens: &AccountTokens,
) -> Result<AccountTokens, AuthError> {
    if tokens.refresh_token.trim().is_empty() {
        return Err(AuthError::Message(
            "没有可用的 Claude 刷新令牌，请重新登录".into(),
        ));
    }
    let body = json!({
        "grant_type": "refresh_token",
        "refresh_token": tokens.refresh_token,
        "client_id": CLAUDE_CLIENT_ID,
    });
    let request = client
        .post(&endpoints.claude_token_url)
        .header(USER_AGENT, CLAUDE_UA)
        .header(ACCEPT, "application/json")
        .header(CONTENT_TYPE, "application/json")
        .timeout(Duration::from_secs(20))
        .json(&body);
    let payload = send_json(request, "刷新 Claude 令牌").await?;
    let (next, _) = parse_claude_token_payload(&payload, Some(tokens))?;
    Ok(next)
}

async fn refresh_codex(
    client: &Client,
    endpoints: &AuthEndpoints,
    tokens: &AccountTokens,
) -> Result<AccountTokens, AuthError> {
    if tokens.refresh_token.trim().is_empty() {
        return Err(AuthError::Message(
            "没有可用的 Codex 刷新令牌，请重新登录".into(),
        ));
    }
    let base = endpoints.codex_issuer.trim_end_matches('/');
    let request = codex_headers(
        client
            .post(format!("{base}/oauth/token"))
            .header(CONTENT_TYPE, "application/json")
            .timeout(Duration::from_secs(20))
            .json(&json!({
                "client_id": CODEX_CLIENT_ID,
                "grant_type": "refresh_token",
                "refresh_token": tokens.refresh_token,
                "refresh_reason": "scheduled",
            })),
    );
    let payload = send_json(request, "刷新 Codex 令牌").await?;
    let (next, _) = parse_codex_token_payload(&payload, Some(tokens), None)?;
    Ok(next)
}

fn parse_claude_token_payload(
    payload: &Value,
    prior: Option<&AccountTokens>,
) -> Result<(AccountTokens, AccountIdentity), AuthError> {
    let access_token = string_field(payload, "access_token").unwrap_or_default();
    if access_token.is_empty() {
        return Err(AuthError::Message("Claude 未返回访问令牌".into()));
    }
    let refresh_token = string_field(payload, "refresh_token")
        .or_else(|| prior.map(|p| p.refresh_token.clone()))
        .unwrap_or_default();
    let expires_at_ms = compute_expiry_ms(payload, None, &access_token);
    let mut identity = AccountIdentity::default();
    if let Some(account) = payload.get("account") {
        identity.email = account
            .get("email_address")
            .or_else(|| account.get("email"))
            .and_then(Value::as_str)
            .map(str::to_string);
    }
    if identity.email.is_none() {
        identity.email = string_field(payload, "email");
    }
    let token_plan = string_field(payload, "subscription_type")
        .or_else(|| {
            payload
                .get("organization")
                .and_then(|org| {
                    org.get("plan_display_name")
                        .or_else(|| org.get("plan_type"))
                })
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .or_else(|| prior.and_then(|p| p.plan.clone()));
    identity.plan = token_plan.clone();
    let subscription_type = string_field(payload, "subscription_type")
        .or_else(|| {
            payload
                .get("organization")
                .and_then(|org| org.get("plan_type"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .or_else(|| prior.and_then(|p| p.subscription_type.clone()));
    let tokens = AccountTokens {
        access_token,
        refresh_token,
        id_token: prior.and_then(|p| p.id_token.clone()),
        account_id: prior.and_then(|p| p.account_id.clone()),
        expires_at_ms,
        plan: token_plan,
        subscription_type,
    };
    Ok((tokens, identity))
}

fn parse_codex_token_payload(
    payload: &Value,
    prior: Option<&AccountTokens>,
    fallback_account_id: Option<&str>,
) -> Result<(AccountTokens, AccountIdentity), AuthError> {
    let access_token = string_field(payload, "access_token").unwrap_or_default();
    if access_token.is_empty() {
        return Err(AuthError::Message("ChatGPT 未返回访问令牌".into()));
    }
    let refresh_token = string_field(payload, "refresh_token")
        .or_else(|| prior.map(|p| p.refresh_token.clone()))
        .unwrap_or_default();
    let id_token =
        string_field(payload, "id_token").or_else(|| prior.and_then(|p| p.id_token.clone()));
    let expires_at_ms = compute_expiry_ms(payload, id_token.as_deref(), &access_token);

    let mut identity = parse_codex_identity(id_token.as_deref(), &access_token);
    if identity.account_id.is_none() {
        identity.account_id = fallback_account_id
            .map(str::to_string)
            .or_else(|| prior.and_then(|p| p.account_id.clone()));
    }
    if identity.plan.is_none() {
        identity.plan = prior.and_then(|p| p.plan.clone());
    }
    let tokens = AccountTokens {
        access_token,
        refresh_token,
        id_token,
        account_id: identity.account_id.clone(),
        expires_at_ms,
        plan: identity.plan.clone(),
        subscription_type: identity.plan.clone(),
    };
    Ok((tokens, identity))
}

fn compute_expiry_ms(payload: &Value, id_token: Option<&str>, access_token: &str) -> i64 {
    if let Some(secs) = payload
        .get("expires_in")
        .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f.max(0.0) as u64)))
    {
        if secs > 0 {
            return now_ms().saturating_add((secs as i64).saturating_mul(1000));
        }
    }
    if let Some(exp) = payload.get("expires_at").and_then(Value::as_i64) {
        if exp > 10_000_000_000 {
            return exp;
        }
        if exp > 0 {
            return exp.saturating_mul(1000);
        }
    }
    let exp = id_token
        .and_then(jwt_claims)
        .and_then(|claims| claims.get("exp").and_then(Value::as_i64))
        .or_else(|| {
            jwt_claims(access_token).and_then(|claims| claims.get("exp").and_then(Value::as_i64))
        });
    if let Some(exp) = exp {
        return exp.saturating_mul(1000);
    }
    now_ms().saturating_add(3_600_000)
}

fn parse_codex_identity(id_token: Option<&str>, access_token: &str) -> AccountIdentity {
    let from_id = id_token.and_then(jwt_claims);
    let from_access = jwt_claims(access_token);
    let claims_iter = [from_id.as_ref(), from_access.as_ref()];
    let mut identity = AccountIdentity::default();
    for claims in claims_iter.into_iter().flatten() {
        if identity.email.is_none() {
            identity.email = claims
                .get("email")
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        if let Some(auth) = claims.get("https://api.openai.com/auth") {
            if identity.account_id.is_none() {
                identity.account_id = auth
                    .get("chatgpt_account_id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
            if identity.plan.is_none() {
                identity.plan = auth
                    .get("chatgpt_plan_type")
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
        }
    }
    identity
}

fn jwt_claims(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?.trim_end_matches('=');
    if payload.is_empty() {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn merge_identity(target: &mut AccountIdentity, fallback: AccountIdentity) {
    if target.email.is_none() {
        target.email = fallback.email;
    }
    if target.plan.is_none() {
        target.plan = fallback.plan;
    }
    if target.account_id.is_none() {
        target.account_id = fallback.account_id;
    }
}

fn apply_claude_identity(tokens: &mut AccountTokens, identity: &AccountIdentity) {
    if identity.plan.is_some() {
        tokens.plan = identity.plan.clone();
        tokens.subscription_type = identity.plan.clone();
    }
}

pub(crate) fn codex_headers(builder: RequestBuilder) -> RequestBuilder {
    builder
        .header(USER_AGENT, CODEX_UA)
        .header(ACCEPT, "application/json")
        .header("originator", "codex_cli_rs")
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub(crate) async fn send_json(request: RequestBuilder, context: &str) -> Result<Value, AuthError> {
    let response = request.send().await.map_err(|err| {
        let reason = if err.is_timeout() {
            "请求超时".to_string()
        } else if err.is_connect() {
            "无法连接服务".to_string()
        } else {
            err.to_string()
        };
        AuthError::Message(format!("{context}失败：{reason}"))
    })?;
    let status = response.status();
    let bytes = response
        .bytes()
        .await
        .map_err(|err| AuthError::Message(format!("{context}失败：读取响应出错（{err}）")))?;
    let parsed = serde_json::from_slice::<Value>(&bytes).ok();
    if !status.is_success() {
        let message = parsed
            .as_ref()
            .map(extract_api_error)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| truncate(&String::from_utf8_lossy(&bytes), 220));
        return Err(AuthError::Http {
            status: status.as_u16(),
            context: context.to_string(),
            message: if message.is_empty() {
                status.canonical_reason().unwrap_or("未知错误").to_string()
            } else {
                message
            },
        });
    }
    parsed.ok_or_else(|| AuthError::Message(format!("{context}失败：响应不是有效 JSON")))
}

fn extract_api_error(value: &Value) -> String {
    if let Some(err) = value.get("error") {
        if let Some(text) = err.as_str() {
            return text.to_string();
        }
        if let Some(message) = err.get("message").and_then(Value::as_str) {
            return message.to_string();
        }
        if let Some(message) = err.get("type").and_then(Value::as_str) {
            return message.to_string();
        }
    }
    if let Some(message) = value.get("error_description").and_then(Value::as_str) {
        return message.to_string();
    }
    if let Some(message) = value.get("message").and_then(Value::as_str) {
        return message.to_string();
    }
    if let Some(code) = value.get("error_code").or_else(|| value.get("code")) {
        if let Some(code) = code.as_str() {
            return code.to_string();
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_jwt(payload: Value) -> String {
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"none"}"#);
        let body = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap());
        format!("{header}.{body}.sig")
    }

    #[test]
    fn normalize_accepts_all_claude_paste_shapes() {
        let expected = "state-1";
        assert_eq!(
            normalize_claude_code("the-code#state-1", expected).unwrap(),
            ("the-code".into(), "state-1".into())
        );
        assert_eq!(
            normalize_claude_code("the-code", expected).unwrap(),
            ("the-code".into(), "state-1".into())
        );
        assert_eq!(
            normalize_claude_code(
                "https://platform.claude.com/oauth/code/callback?code=url-code&state=state-1",
                expected
            )
            .unwrap(),
            ("url-code".into(), "state-1".into())
        );
        assert_eq!(
            normalize_claude_code(
                "https://platform.claude.com/oauth/code/callback?code=url-code#state-1",
                expected
            )
            .unwrap(),
            ("url-code".into(), "state-1".into())
        );
        assert!(normalize_claude_code("the-code#wrong", expected).is_err());
        assert!(normalize_claude_code("  ", expected).is_err());
    }

    #[test]
    fn codex_identity_reads_id_token_claims() {
        let id = fake_jwt(json!({
            "email": "dev@example.com",
            "https://api.openai.com/auth": {
                "chatgpt_account_id": "acct-123",
                "chatgpt_plan_type": "plus"
            },
            "exp": 1_900_000_000_i64
        }));
        let identity = parse_codex_identity(Some(&id), "opaque-access");
        assert_eq!(identity.email.as_deref(), Some("dev@example.com"));
        assert_eq!(identity.account_id.as_deref(), Some("acct-123"));
        assert_eq!(identity.plan.as_deref(), Some("plus"));
        let tokens = AccountTokens {
            access_token: "opaque-access".into(),
            refresh_token: "r".into(),
            id_token: Some(id),
            account_id: Some("acct-123".into()),
            expires_at_ms: 1,
            plan: Some("plus".into()),
            subscription_type: Some("plus".into()),
        };
        let payload = json!({ "access_token": "fresh", "expires_in": 3600 });
        let (next, _) = parse_codex_token_payload(&payload, Some(&tokens), None).unwrap();
        assert_eq!(next.refresh_token, "r");
        assert_eq!(next.account_id.as_deref(), Some("acct-123"));
        assert_eq!(next.plan.as_deref(), Some("plus"));
        assert!(next.expires_at_ms > now_ms());
    }
}
