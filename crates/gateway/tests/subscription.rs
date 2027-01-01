//! P1 subscription account integration tests: OAuth flows, encrypted vault,
//! quota refresh, forwarding headers, token refresh retry and account rotation.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentx_auth::{
    AccountTokens, AuthEndpoints, CredentialVault, SubscriptionKind, CLAUDE_CLIENT_ID,
    CODEX_CLIENT_ID,
};
use agentx_config::{AccountConfig, AppConfig, AuthMode, ProviderConfig};
use agentx_core::Protocol;
use agentx_gateway::AppState;
use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tower::ServiceExt;

async fn spawn(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

async fn make_state(
    dir: &std::path::Path,
    cfg: AppConfig,
    endpoints: AuthEndpoints,
) -> (AppState, std::path::PathBuf) {
    let config_path = dir.join("config.json");
    tokio::fs::write(&config_path, serde_json::to_vec_pretty(&cfg).unwrap())
        .await
        .unwrap();
    let usage_path = dir.join("usage.jsonl");
    let state = AppState::load_with_endpoints(config_path, usage_path.clone(), endpoints)
        .await
        .unwrap();
    (state, usage_path)
}

async fn call(state: &AppState, mut req: Request<Body>) -> (StatusCode, Vec<u8>) {
    let key = state
        .config_snapshot()
        .await
        .gateway
        .api_key
        .unwrap_or_default();
    req.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {key}").parse().unwrap(),
    );
    let resp = agentx_gateway::router(state.clone())
        .oneshot(req)
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    (status, bytes.to_vec())
}

fn subscription_provider(
    id: &str,
    kind: SubscriptionKind,
    protocol: Protocol,
    base_url: &str,
    models: &[&str],
) -> ProviderConfig {
    ProviderConfig {
        id: id.into(),
        name: id.into(),
        protocol,
        base_url: base_url.into(),
        base_urls: HashMap::new(),
        auth_mode: AuthMode::Subscription,
        subscription_kind: Some(kind),
        api_keys: vec![],
        accounts: vec![],
        models: models.iter().map(|s| s.to_string()).collect(),
        available_models: Vec::new(),
        model_map: HashMap::new(),
        model_settings: HashMap::new(),
        enabled: true,
        accent: "#6E73F7".into(),
        headers: HashMap::new(),
        extra_body: HashMap::new(),
        client_identity: Default::default(),
    }
}

fn fake_jwt(claims: Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"none"}"#);
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
    format!("{header}.{payload}.sig")
}

fn query_param(url: &str, key: &str) -> String {
    let query = url.split_once('?').map(|(_, q)| q).unwrap_or("");
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == key {
            return v.to_string();
        }
    }
    String::new()
}

#[derive(Default)]
struct ClaudeMock {
    profile_calls: AtomicUsize,
    refresh_calls: AtomicUsize,
    message_auth: Mutex<String>,
    message_beta: Mutex<String>,
    message_model: Mutex<String>,
}

async fn claude_token_handler(
    State(st): State<Arc<ClaudeMock>>,
    Json(body): Json<Value>,
) -> Response {
    match body["grant_type"].as_str() {
        Some("authorization_code") => {
            assert_eq!(body["client_id"], CLAUDE_CLIENT_ID);
            assert_eq!(body["code"], "claude-auth-code");
            assert_eq!(
                body["redirect_uri"],
                "https://platform.claude.com/oauth/code/callback"
            );
            assert!(body["code_verifier"]
                .as_str()
                .is_some_and(|s| !s.is_empty()));
            assert!(body["state"].as_str().is_some_and(|s| !s.is_empty()));
            Json(json!({
                "access_token": "claude-access-1",
                "refresh_token": "claude-refresh-1",
                "expires_in": 3600,
                "account": { "email_address": "claude@example.com" }
            }))
            .into_response()
        }
        Some("refresh_token") => {
            st.refresh_calls.fetch_add(1, Ordering::SeqCst);
            assert_eq!(body["refresh_token"], "claude-refresh-1");
            Json(json!({
                "access_token": "claude-access-2",
                "refresh_token": "claude-refresh-2",
                "expires_in": 3600
            }))
            .into_response()
        }
        _ => (StatusCode::BAD_REQUEST, Json(json!({"error": "bad_grant"}))).into_response(),
    }
}

async fn claude_profile_handler(State(st): State<Arc<ClaudeMock>>, headers: HeaderMap) -> Response {
    st.profile_calls.fetch_add(1, Ordering::SeqCst);
    assert_eq!(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        Some("Bearer claude-access-1")
    );
    Json(json!({
        "account": { "email_address": "claude@example.com" },
        "organization": { "plan_display_name": "Claude Max", "plan_type": "max" }
    }))
    .into_response()
}

async fn claude_usage_handler(headers: HeaderMap) -> Response {
    assert_eq!(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        Some("Bearer claude-access-1")
    );
    assert!(headers
        .get("anthropic-beta")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("oauth-2025-04-20")));
    Json(json!({
        "five_hour": { "utilization": 25.5, "resets_at": "2026-12-30T20:00:00Z" },
        "seven_day": { "utilization": 10, "resets_at": "2027-01-05T00:00:00Z" },
        "seven_day_opus": null
    }))
    .into_response()
}

async fn claude_messages_handler(
    State(st): State<Arc<ClaudeMock>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    *st.message_auth.lock().unwrap() = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    *st.message_beta.lock().unwrap() = headers
        .get("anthropic-beta")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    *st.message_model.lock().unwrap() = body["model"].as_str().unwrap_or("").to_string();
    Json(json!({
        "id": "msg_1",
        "type": "message",
        "role": "assistant",
        "model": "upstream-claude",
        "content": [{ "type": "text", "text": "hello from claude" }],
        "stop_reason": "end_turn",
        "usage": { "input_tokens": 10, "output_tokens": 5 }
    }))
    .into_response()
}

#[tokio::test]
async fn claude_subscription_login_quota_and_forwarding_flow() {
    let mock = Arc::new(ClaudeMock::default());
    let app = Router::new()
        .route("/oauth/authorize", get(|| async { "ok" }))
        .route("/v1/oauth/token", post(claude_token_handler))
        .route("/api/oauth/profile", get(claude_profile_handler))
        .route("/api/oauth/usage", get(claude_usage_handler))
        .route("/v1/messages", post(claude_messages_handler))
        .with_state(mock.clone());
    let base = spawn(app).await;
    let endpoints = AuthEndpoints {
        claude_authorize_url: format!("{base}/oauth/authorize"),
        claude_token_url: format!("{base}/v1/oauth/token"),
        claude_redirect_uri: "https://platform.claude.com/oauth/code/callback".into(),
        claude_profile_url: format!("{base}/api/oauth/profile"),
        claude_usage_url: format!("{base}/api/oauth/usage"),
        codex_issuer: base.clone(),
        codex_usage_url: format!("{base}/backend-api/wham/usage"),
    };

    let provider = subscription_provider(
        "claude-sub",
        SubscriptionKind::ClaudeCode,
        Protocol::Anthropic,
        &base,
        &["claude-test"],
    );
    let cfg = AppConfig {
        providers: vec![provider],
        ..AppConfig::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let (state, _) = make_state(dir.path(), cfg, endpoints).await;

    // Start login.
    let (status, body) = call(
        &state,
        Request::post("/api/providers/claude-sub/accounts/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let started: Value = serde_json::from_slice(&body).unwrap();
    let session_id = started["sessionId"].as_str().unwrap().to_string();
    let verify_url = started["verificationUrl"].as_str().unwrap();
    assert_eq!(query_param(verify_url, "client_id"), CLAUDE_CLIENT_ID);
    assert_eq!(query_param(verify_url, "code_challenge_method"), "S256");
    assert_eq!(
        query_param(verify_url, "redirect_uri"),
        "https%3A%2F%2Fplatform.claude.com%2Foauth%2Fcode%2Fcallback"
    );
    assert!(!query_param(verify_url, "code_challenge").is_empty());
    let oauth_state = query_param(verify_url, "state");
    assert!(!oauth_state.is_empty());

    // Complete login by pasting `code#state`.
    let (status, body) = call(
        &state,
        Request::post(format!(
            "/api/providers/claude-sub/accounts/login/{session_id}/complete"
        ))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({ "code": format!("claude-auth-code#{oauth_state}") }).to_string(),
        ))
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let completed: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(completed["state"], "done");
    let account = completed["account"].clone();
    let account_id = account["id"].as_str().unwrap().to_string();
    assert_eq!(account["label"], "claude@example.com");
    assert_eq!(account["plan"], "Claude Max");
    assert_eq!(account["status"], "active");
    assert_eq!(mock.profile_calls.load(Ordering::SeqCst), 1);

    // Management API and config never expose tokens; vault is encrypted on disk.
    let (status, body) = call(
        &state,
        Request::get("/api/providers").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let providers_text = String::from_utf8(body).unwrap();
    assert!(!providers_text.contains("claude-access-1"));
    assert!(!providers_text.contains("claude-refresh-1"));
    assert!(providers_text.contains("claude@example.com"));
    let config_text = tokio::fs::read_to_string(dir.path().join("config.json"))
        .await
        .unwrap();
    assert!(!config_text.contains("claude-access-1"));
    assert!(!config_text.contains("claude-refresh-1"));
    let vault_text = String::from_utf8_lossy(
        &tokio::fs::read(dir.path().join("credentials.enc"))
            .await
            .unwrap(),
    )
    .to_string();
    assert!(!vault_text.contains("claude-access-1"));
    assert!(!vault_text.contains("claude-refresh-1"));

    // Quota refresh.
    let (status, body) = call(
        &state,
        Request::post(format!(
            "/api/providers/claude-sub/accounts/{account_id}/quota"
        ))
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let account: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(account["quota"]["windows"].as_array().unwrap().len(), 2);
    assert_eq!(account["quota"]["windows"][0]["label"], "5 小时");
    assert_eq!(account["quota"]["windows"][0]["usedPercent"], 25.5);

    // Forward an Anthropic Messages request using the subscription token.
    let (status, body) = call(
        &state,
        Request::post("/v1/messages")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "model": "claude-test",
                    "max_tokens": 32,
                    "messages": [{ "role": "user", "content": "hi" }]
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let response: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(response["content"][0]["text"], "hello from claude");
    assert_eq!(*mock.message_auth.lock().unwrap(), "Bearer claude-access-1");
    assert!(mock
        .message_beta
        .lock()
        .unwrap()
        .contains("oauth-2025-04-20"));
    assert_eq!(*mock.message_model.lock().unwrap(), "claude-test");

    // Deleting the provider also clears its account credential from the vault.
    let (status, _) = call(
        &state,
        Request::delete("/api/providers/claude-sub")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let vault = CredentialVault::new(dir.path().join("credentials.enc"));
    assert!(vault.get(&account_id).unwrap().is_none());
}

#[tokio::test]
async fn provider_api_creates_subscription_provider_with_validation() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig::default();
    let (state, _) = make_state(dir.path(), cfg, AuthEndpoints::default()).await;

    // Missing subscriptionKind is rejected.
    let (status, _) = call(
        &state,
        Request::post("/api/providers")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "name": "Bad Sub",
                    "protocol": "anthropic",
                    "baseUrl": "https://api.anthropic.com",
                    "authMode": "subscription"
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Valid subscription provider is created without API keys or accounts.
    let (status, body) = call(
        &state,
        Request::post("/api/providers")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "name": "Claude Sub",
                    "protocol": "anthropic",
                    "baseUrl": "https://api.anthropic.com",
                    "authMode": "subscription",
                    "subscriptionKind": "claudeCode",
                    "models": ["claude-sonnet-4-5"]
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&body)
    );
    let created: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(created["authMode"], "subscription");
    assert_eq!(created["subscriptionKind"], "claudeCode");
    assert_eq!(created["apiKeyCount"], 0);
    assert_eq!(created["accounts"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn quick_login_cancel_leaves_no_provider_and_success_creates_one() {
    let mock = Arc::new(ClaudeMock::default());
    let app = Router::new()
        .route("/oauth/authorize", get(|| async { "ok" }))
        .route("/v1/oauth/token", post(claude_token_handler))
        .route("/api/oauth/profile", get(claude_profile_handler))
        .with_state(mock.clone());
    let base = spawn(app).await;
    let endpoints = AuthEndpoints {
        claude_authorize_url: format!("{base}/oauth/authorize"),
        claude_token_url: format!("{base}/v1/oauth/token"),
        claude_profile_url: format!("{base}/api/oauth/profile"),
        ..AuthEndpoints::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let (state, _) = make_state(dir.path(), AppConfig::default(), endpoints).await;

    // Start a quick login, then cancel it: no provider may be created.
    let (status, body) = call(
        &state,
        Request::post("/api/subscription/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"kind":"claudeCode"}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let started: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(started["state"], "waiting");
    assert_eq!(started["providerId"], "");
    let session_id = started["sessionId"].as_str().unwrap().to_string();
    let (_, body) = call(
        &state,
        Request::get("/api/providers").body(Body::empty()).unwrap(),
    )
    .await;
    assert!(serde_json::from_slice::<Value>(&body)
        .unwrap()
        .as_array()
        .unwrap()
        .is_empty());

    let (status, body) = call(
        &state,
        Request::post(format!("/api/subscription/login/{session_id}/cancel"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["state"],
        "canceled"
    );
    let (_, body) = call(
        &state,
        Request::get("/api/providers").body(Body::empty()).unwrap(),
    )
    .await;
    assert!(serde_json::from_slice::<Value>(&body)
        .unwrap()
        .as_array()
        .unwrap()
        .is_empty());

    // A new quick login completed with the pasted code creates the provider then.
    let (status, body) = call(
        &state,
        Request::post("/api/subscription/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"kind":"claudeCode"}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let started: Value = serde_json::from_slice(&body).unwrap();
    let session_id = started["sessionId"].as_str().unwrap().to_string();
    let verify_url = started["verificationUrl"].as_str().unwrap();
    let oauth_state = query_param(verify_url, "state");
    let (status, body) = call(
        &state,
        Request::post(format!("/api/subscription/login/{session_id}/complete"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "code": format!("claude-auth-code#{oauth_state}") }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let completed: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(completed["state"], "done");
    let provider_id = completed["providerId"].as_str().unwrap().to_string();
    assert_eq!(provider_id, "claude-code");
    assert_eq!(completed["account"]["label"], "claude@example.com");

    let (_, body) = call(
        &state,
        Request::get("/api/providers").body(Body::empty()).unwrap(),
    )
    .await;
    let providers: Value = serde_json::from_slice(&body).unwrap();
    let providers = providers.as_array().unwrap();
    assert_eq!(providers.len(), 1);
    assert_eq!(providers[0]["id"], provider_id);
    assert_eq!(providers[0]["name"], "Claude Code 订阅");
    assert_eq!(providers[0]["protocol"], "anthropic");
    assert_eq!(providers[0]["baseUrl"], "https://api.anthropic.com");
    assert_eq!(providers[0]["authMode"], "subscription");
    assert_eq!(providers[0]["subscriptionKind"], "claudeCode");
    assert_eq!(providers[0]["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(providers[0]["accounts"][0]["label"], "claude@example.com");
}

#[derive(Default)]
struct CodexMock {
    poll_calls: AtomicUsize,
    refresh_calls: AtomicUsize,
    response_calls: AtomicUsize,
    response_auth: Mutex<String>,
    response_account: Mutex<String>,
    response_originator: Mutex<String>,
}

fn codex_id_token() -> String {
    fake_jwt(json!({
        "email": "codex@example.com",
        "https://api.openai.com/auth": {
            "chatgpt_account_id": "acct-codex",
            "chatgpt_plan_type": "plus"
        },
        "exp": 4_000_000_000_i64
    }))
}

async fn codex_usercode() -> Response {
    Json(json!({
        "device_auth_id": "dev-1",
        "user_code": "ABCD-1234",
        "interval": "0"
    }))
    .into_response()
}

async fn codex_device_token(State(st): State<Arc<CodexMock>>) -> Response {
    if st.poll_calls.fetch_add(1, Ordering::SeqCst) == 0 {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "authorization_pending"})),
        )
            .into_response();
    }
    Json(json!({
        "authorization_code": "codex-auth-code",
        "code_verifier": "codex-verifier"
    }))
    .into_response()
}

async fn codex_token(
    State(st): State<Arc<CodexMock>>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if content_type.contains("application/x-www-form-urlencoded") {
        assert!(body.contains("grant_type=authorization_code"));
        assert!(body.contains("code=codex-auth-code"));
        assert!(body.contains("code_verifier=codex-verifier"));
        assert!(body.contains(&format!("client_id={CODEX_CLIENT_ID}")));
        assert!(body.contains("redirect_uri="));
        assert_eq!(
            headers.get("originator").and_then(|v| v.to_str().ok()),
            Some("codex_cli_rs")
        );
        return Json(json!({
            "id_token": codex_id_token(),
            "access_token": "codex-access-1",
            "refresh_token": "codex-refresh-1"
        }))
        .into_response();
    }

    let parsed: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(parsed["grant_type"], "refresh_token");
    assert_eq!(parsed["refresh_token"], "codex-refresh-1");
    assert_eq!(parsed["client_id"], CODEX_CLIENT_ID);
    st.refresh_calls.fetch_add(1, Ordering::SeqCst);
    Json(json!({
        "id_token": codex_id_token(),
        "access_token": "codex-access-2",
        "refresh_token": "codex-refresh-2",
        "expires_in": 3600
    }))
    .into_response()
}

async fn codex_usage(headers: HeaderMap) -> Response {
    assert_eq!(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        Some("Bearer codex-access-1")
    );
    assert_eq!(
        headers
            .get("chatgpt-account-id")
            .and_then(|v| v.to_str().ok()),
        Some("acct-codex")
    );
    Json(json!({
        "plan_type": "pro",
        "rate_limit": {
            "primary_window": {
                "used_percent": 15,
                "limit_window_seconds": 18000,
                "reset_after_seconds": 600
            },
            "secondary_window": {
                "used_percent": 63,
                "limit_window_seconds": 604800,
                "reset_at": 1_800_000_000
            }
        },
        "credits": { "has_credits": true, "balance": "12.5" }
    }))
    .into_response()
}

async fn codex_responses(State(st): State<Arc<CodexMock>>, headers: HeaderMap) -> Response {
    let previous = st.response_calls.fetch_add(1, Ordering::SeqCst);
    if previous == 0 {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": { "message": "token expired" } })),
        )
            .into_response();
    }
    *st.response_auth.lock().unwrap() = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    *st.response_account.lock().unwrap() = headers
        .get("chatgpt-account-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    *st.response_originator.lock().unwrap() = headers
        .get("originator")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    Json(json!({
        "id": "resp_1",
        "object": "response",
        "status": "completed",
        "model": "gpt-codex",
        "output": [{
            "type": "message",
            "role": "assistant",
            "content": [{ "type": "output_text", "text": "codex ok" }]
        }],
        "usage": { "input_tokens": 4, "output_tokens": 2, "total_tokens": 6 }
    }))
    .into_response()
}

#[tokio::test]
async fn codex_device_login_quota_refresh_and_401_retry() {
    let mock = Arc::new(CodexMock::default());
    let app = Router::new()
        .route("/api/accounts/deviceauth/usercode", post(codex_usercode))
        .route("/api/accounts/deviceauth/token", post(codex_device_token))
        .route("/oauth/token", post(codex_token))
        .route("/backend-api/wham/usage", get(codex_usage))
        .route("/backend-api/codex/responses", post(codex_responses))
        .with_state(mock.clone());
    let base = spawn(app).await;
    let endpoints = AuthEndpoints {
        codex_issuer: base.clone(),
        codex_usage_url: format!("{base}/backend-api/wham/usage"),
        ..AuthEndpoints::default()
    };

    let cfg = AppConfig::default();
    let dir = tempfile::tempdir().unwrap();
    let (state, _) = make_state(dir.path(), cfg, endpoints).await;

    // Quick login starts without a provider. No provider is added to the list
    // while authorization is still pending.
    let (status, body) = call(
        &state,
        Request::post("/api/subscription/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"kind":"codex"}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let started: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(started["providerId"], "");
    assert_eq!(started["userCode"], "ABCD-1234");
    assert!(started["verificationUrl"]
        .as_str()
        .unwrap()
        .ends_with("/codex/device"));
    let session_id = started["sessionId"].as_str().unwrap().to_string();
    let (_, body) = call(
        &state,
        Request::get("/api/providers").body(Body::empty()).unwrap(),
    )
    .await;
    let pending: Value = serde_json::from_slice(&body).unwrap();
    assert!(pending.as_array().unwrap().is_empty());

    // Poll until the background device-code task finishes.
    let mut completed: Option<Value> = None;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let (status, body) = call(
            &state,
            Request::get(format!("/api/subscription/login/{session_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let session: Value = serde_json::from_slice(&body).unwrap();
        if session["state"] == "done" {
            completed = Some(session);
            break;
        }
        if session["state"] == "failed" {
            panic!("codex login failed: {session}");
        }
    }
    let completed = completed.expect("codex login did not complete");
    let provider_id = completed["providerId"].as_str().unwrap().to_string();
    assert!(!provider_id.is_empty());
    let account = completed["account"].clone();
    let account_id = account["id"].as_str().unwrap().to_string();
    assert_eq!(account["label"], "codex@example.com");
    assert_eq!(account["plan"], "plus");
    assert_eq!(account["status"], "active");
    assert_eq!(mock.poll_calls.load(Ordering::SeqCst), 2);

    // The provider is created only after authorization succeeds.
    let (_, body) = call(
        &state,
        Request::get("/api/providers").body(Body::empty()).unwrap(),
    )
    .await;
    let providers: Value = serde_json::from_slice(&body).unwrap();
    let providers = providers.as_array().unwrap();
    assert_eq!(providers.len(), 1);
    let created = &providers[0];
    assert_eq!(created["id"], provider_id);
    assert_eq!(created["name"], "Codex 订阅");
    assert_eq!(created["protocol"], "responses");
    assert_eq!(created["baseUrl"], "https://chatgpt.com/backend-api/codex");
    assert_eq!(created["authMode"], "subscription");
    assert_eq!(created["subscriptionKind"], "codex");
    assert_eq!(created["accounts"][0]["id"], account_id);

    // Point the created provider at the mock upstream for quota and forwarding checks.
    let (status, body) = call(
        &state,
        Request::put(format!("/api/providers/{provider_id}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "baseUrl": format!("{base}/backend-api/codex"),
                    "models": ["gpt-codex"]
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));

    // Quota refresh.
    let (status, body) = call(
        &state,
        Request::post(format!(
            "/api/providers/{provider_id}/accounts/{account_id}/quota"
        ))
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let account: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(account["quota"]["plan"], "pro");
    assert_eq!(account["quota"]["windows"].as_array().unwrap().len(), 2);
    assert_eq!(account["quota"]["creditsBalance"], "12.5");

    // First upstream call returns 401: gateway refreshes and retries once.
    let (status, body) = call(
        &state,
        Request::post("/v1/responses")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "model": "gpt-codex", "input": "hello" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let response: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(response["output"][0]["content"][0]["text"], "codex ok");
    assert_eq!(mock.response_calls.load(Ordering::SeqCst), 2);
    assert_eq!(mock.refresh_calls.load(Ordering::SeqCst), 1);
    assert_eq!(*mock.response_auth.lock().unwrap(), "Bearer codex-access-2");
    assert_eq!(*mock.response_account.lock().unwrap(), "acct-codex");
    assert_eq!(*mock.response_originator.lock().unwrap(), "codex_cli_rs");
}

#[tokio::test]
async fn subscription_account_rotation_skips_revoked_account() {
    let seen_auth = Arc::new(Mutex::new(String::new()));
    let seen = seen_auth.clone();
    let app = Router::new()
        .route(
            "/v1/messages",
            post(move |headers: HeaderMap| {
                let seen = seen.clone();
                async move {
                    let auth = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    *seen.lock().unwrap() = auth.clone();
                    if auth != "Bearer valid-token-b" {
                        return (
                            StatusCode::UNAUTHORIZED,
                            Json(json!({ "error": { "message": "bad token" } })),
                        )
                            .into_response();
                    }
                    Json(json!({
                        "id": "msg_b",
                        "type": "message",
                        "role": "assistant",
                        "model": "claude-test",
                        "content": [{ "type": "text", "text": "from account b" }],
                        "stop_reason": "end_turn",
                        "usage": { "input_tokens": 1, "output_tokens": 1 }
                    }))
                    .into_response()
                }
            }),
        )
        .route(
            "/v1/oauth/token",
            post(|| async {
                (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "invalid_grant", "error_description": "refresh token reused" })),
                )
                    .into_response()
            }),
        );
    let base = spawn(app).await;
    let endpoints = AuthEndpoints {
        claude_token_url: format!("{base}/v1/oauth/token"),
        codex_issuer: base.clone(),
        ..AuthEndpoints::default()
    };

    let mut provider = subscription_provider(
        "claude-rotate",
        SubscriptionKind::ClaudeCode,
        Protocol::Anthropic,
        &base,
        &["claude-test"],
    );
    provider.accounts = vec![
        AccountConfig {
            id: "acct-a".into(),
            kind: SubscriptionKind::ClaudeCode,
            label: "a@example.com".into(),
            email: Some("a@example.com".into()),
            plan: None,
            enabled: true,
            status: agentx_auth::AccountStatus::Active,
            expires_at_ms: 0,
            last_error: None,
            quota: None,
            created_at_ms: 1,
            updated_at_ms: 1,
        },
        AccountConfig {
            id: "acct-b".into(),
            kind: SubscriptionKind::ClaudeCode,
            label: "b@example.com".into(),
            email: Some("b@example.com".into()),
            plan: None,
            enabled: true,
            status: agentx_auth::AccountStatus::Active,
            expires_at_ms: 4_000_000_000_000,
            last_error: None,
            quota: None,
            created_at_ms: 1,
            updated_at_ms: 1,
        },
    ];
    let cfg = AppConfig {
        providers: vec![provider],
        ..AppConfig::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let vault = CredentialVault::new(dir.path().join("credentials.enc"));
    vault
        .put(
            "acct-a",
            AccountTokens {
                access_token: "expired-a".into(),
                refresh_token: "revoked-refresh".into(),
                id_token: None,
                account_id: None,
                expires_at_ms: 0,
                plan: None,
                subscription_type: None,
            },
        )
        .unwrap();
    vault
        .put(
            "acct-b",
            AccountTokens {
                access_token: "valid-token-b".into(),
                refresh_token: "refresh-b".into(),
                id_token: None,
                account_id: None,
                expires_at_ms: 4_000_000_000_000,
                plan: None,
                subscription_type: None,
            },
        )
        .unwrap();
    let (state, _) = make_state(dir.path(), cfg, endpoints).await;

    let (status, body) = call(
        &state,
        Request::post("/v1/messages")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "model": "claude-test",
                    "max_tokens": 16,
                    "messages": [{ "role": "user", "content": "hi" }]
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let response: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(response["content"][0]["text"], "from account b");
    assert_eq!(*seen_auth.lock().unwrap(), "Bearer valid-token-b");

    let cfg = state.config_snapshot().await;
    let accounts = &cfg.providers[0].accounts;
    assert_eq!(accounts[0].status, agentx_auth::AccountStatus::NeedsReauth);
    assert!(accounts[0].last_error.is_some());
    assert_eq!(accounts[1].status, agentx_auth::AccountStatus::Active);
}

#[tokio::test]
async fn rate_limited_subscription_account_rests_and_is_skipped() {
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_route = seen.clone();
    let app = Router::new().route(
        "/v1/messages",
        post(move |headers: HeaderMap| {
            let seen = seen_route.clone();
            async move {
                let auth = headers
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                seen.lock().unwrap().push(auth.clone());
                if auth == "Bearer token-a" {
                    return (
                        StatusCode::TOO_MANY_REQUESTS,
                        [(header::RETRY_AFTER, "30")],
                        Json(json!({ "error": { "message": "rate limited" } })),
                    )
                        .into_response();
                }
                Json(json!({
                    "id": "msg_b",
                    "type": "message",
                    "role": "assistant",
                    "model": "claude-test",
                    "content": [{ "type": "text", "text": "from account b" }],
                    "stop_reason": "end_turn",
                    "usage": { "input_tokens": 1, "output_tokens": 1 }
                }))
                .into_response()
            }
        }),
    );
    let base = spawn(app).await;
    let mut provider = subscription_provider(
        "claude-rest",
        SubscriptionKind::ClaudeCode,
        Protocol::Anthropic,
        &base,
        &["claude-test"],
    );
    let make_account = |id: &str, email: &str| AccountConfig {
        id: id.into(),
        kind: SubscriptionKind::ClaudeCode,
        label: email.into(),
        email: Some(email.into()),
        plan: None,
        enabled: true,
        status: agentx_auth::AccountStatus::Active,
        expires_at_ms: 4_000_000_000_000,
        last_error: None,
        quota: None,
        created_at_ms: 1,
        updated_at_ms: 1,
    };
    provider.accounts = vec![
        make_account("acct-a", "a@example.com"),
        make_account("acct-b", "b@example.com"),
    ];
    let cfg = AppConfig {
        providers: vec![provider],
        ..AppConfig::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let vault = CredentialVault::new(dir.path().join("credentials.enc"));
    for (id, token) in [("acct-a", "token-a"), ("acct-b", "token-b")] {
        vault
            .put(
                id,
                AccountTokens {
                    access_token: token.into(),
                    refresh_token: format!("refresh-{token}"),
                    id_token: None,
                    account_id: None,
                    expires_at_ms: 4_000_000_000_000,
                    plan: None,
                    subscription_type: None,
                },
            )
            .unwrap();
    }
    let (state, _) = make_state(dir.path(), cfg, AuthEndpoints::default()).await;

    for _ in 0..3 {
        let (status, body) = call(
            &state,
            Request::post("/v1/messages")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "model": "claude-test",
                        "max_tokens": 16,
                        "messages": [{ "role": "user", "content": "hi" }]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    }
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            "Bearer token-a",
            "Bearer token-b",
            "Bearer token-b",
            "Bearer token-b",
        ]
    );
}
