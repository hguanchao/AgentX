//! Key pools, custom headers, extra body and protocol detection integration tests.

use std::collections::HashMap;
use std::sync::Arc;

use agentx_config::{AppConfig, ModelSettings, ProviderConfig};
use agentx_core::Protocol;
use agentx_gateway::AppState;
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::routing::post;
use axum::Router;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tower::ServiceExt;

fn provider(id: &str, base_url: &str) -> ProviderConfig {
    ProviderConfig {
        id: id.to_string(),
        name: id.to_string(),
        protocol: Protocol::OpenAi,
        base_url: base_url.to_string(),
        base_urls: HashMap::new(),
        auth_mode: agentx_config::AuthMode::ApiKey,
        subscription_kind: None,
        api_keys: vec!["sk-test".to_string()],
        accounts: Vec::new(),
        models: vec!["m".to_string()],
        available_models: Vec::new(),
        model_map: HashMap::new(),
        model_settings: HashMap::new(),
        enabled: true,
        accent: "#6E73F7".to_string(),
        headers: HashMap::new(),
        extra_body: HashMap::new(),
        client_identity: Default::default(),
    }
}

async fn make_state(dir: &std::path::Path, providers: Vec<ProviderConfig>) -> AppState {
    let cfg = AppConfig {
        providers,
        ..AppConfig::default()
    };
    let config_path = dir.join("config.json");
    tokio::fs::write(&config_path, serde_json::to_vec_pretty(&cfg).unwrap())
        .await
        .unwrap();
    AppState::load(config_path, dir.join("usage.jsonl"))
        .await
        .unwrap()
}

async fn call_json(
    state: &AppState,
    method: Method,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let key = state
        .config_snapshot()
        .await
        .gateway
        .api_key
        .unwrap_or_default();
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {key}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = agentx_gateway::router(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

fn completion_json(content: &str) -> Value {
    json!({
        "id": "chatcmpl-test",
        "object": "chat.completion",
        "created": 0,
        "model": "up-model",
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": content },
            "finish_reason": "stop"
        }],
        "usage": { "prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5 }
    })
}

async fn spawn_upstream(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}/v1")
}

#[tokio::test]
async fn provider_crud_supports_key_pool_headers_and_extra_body() {
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), Vec::new()).await;

    let (status, created) = call_json(
        &state,
        Method::POST,
        "/api/providers",
        json!({
            "name": "Pool",
            "protocol": "openai",
            "baseUrl": "https://example.com/v1",
            "apiKeys": ["sk-one", "sk-two", "sk-one", "  "],
            "models": ["m1"],
            "headers": { "X-Team": " core " },
            "extraBody": { "service_tier": "flex", "!top_p": 0.5 }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let raw = created.to_string();
    assert!(!raw.contains("sk-one"), "raw key leaked: {raw}");
    assert!(!raw.contains("sk-two"), "raw key leaked: {raw}");
    assert_eq!(created["apiKeyCount"], 2);
    assert_eq!(created["hasApiKey"], true);
    assert_eq!(created["apiKeyPreviews"].as_array().unwrap().len(), 2);
    assert_eq!(created["headers"]["X-Team"], "core");
    assert_eq!(created["extraBody"]["service_tier"], "flex");
    assert_eq!(created["extraBody"]["!top_p"], 0.5);
    let id = created["id"].as_str().unwrap().to_string();

    // Legacy single-key creates are still accepted.
    let (status, legacy) = call_json(
        &state,
        Method::POST,
        "/api/providers",
        json!({
            "name": "Legacy",
            "protocol": "openai",
            "baseUrl": "https://legacy.example/v1",
            "apiKey": "sk-legacy"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{legacy}");
    assert_eq!(legacy["apiKeyCount"], 1);
    assert_eq!(legacy["apiKeyPreviews"][0], "sk-...gacy");

    // Remove index 0, append deduplicated keys and replace headers/extra body.
    let (status, updated) = call_json(
        &state,
        Method::PUT,
        &format!("/api/providers/{id}"),
        json!({
            "removeApiKeys": [0, 99],
            "addApiKeys": ["sk-two", "sk-three"],
            "headers": { "Authorization": "Bearer custom", "X-Trace": "on" },
            "extraBody": { "user": "abc" }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    let raw = updated.to_string();
    assert!(!raw.contains("sk-three"), "raw key leaked: {raw}");
    assert_eq!(updated["apiKeyCount"], 2);
    assert_eq!(updated["apiKeyPreviews"][0], "sk-...-two");
    assert_eq!(updated["apiKeyPreviews"][1], "sk-...hree");
    assert_eq!(updated["headers"]["Authorization"], "Bearer custom");
    assert_eq!(updated["extraBody"]["user"], "abc");

    // Invalid header names and reserved extra body fields are rejected.
    let (status, invalid_header) = call_json(
        &state,
        Method::POST,
        "/api/providers",
        json!({
            "name": "Bad Header",
            "protocol": "openai",
            "baseUrl": "https://x.example/v1",
            "headers": { "Bad Header": "x" }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid_header}");
    assert!(invalid_header["error"].as_str().unwrap().contains("请求头"));

    let (status, invalid_body) = call_json(
        &state,
        Method::POST,
        "/api/providers",
        json!({
            "name": "Bad Extra",
            "protocol": "openai",
            "baseUrl": "https://x.example/v1",
            "extraBody": { "!model": "evil" }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid_body}");
    assert!(invalid_body["error"].as_str().unwrap().contains("受控字段"));
}

#[derive(Debug, Clone)]
struct SeenRequest {
    auth: String,
    trace: String,
    body: Value,
}

#[tokio::test]
async fn proxy_applies_custom_headers_and_extra_body_on_both_paths() {
    let seen: Arc<Mutex<Vec<SeenRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_route = seen.clone();
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| {
            let seen = seen_route.clone();
            async move {
                let auth = req
                    .headers()
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                let trace = req
                    .headers()
                    .get("x-trace")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20)
                    .await
                    .unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                seen.lock().await.push(SeenRequest { auth, trace, body });
                axum::Json(completion_json("hello"))
            }
        }),
    );
    let base_url = spawn_upstream(upstream).await;

    let mut cfg = provider("headers", &base_url);
    cfg.api_keys = vec!["pool-key".to_string()];
    cfg.headers = HashMap::from([
        (
            "authorization".to_string(),
            "Bearer custom-auth".to_string(),
        ),
        ("X-Trace".to_string(), "trace-1".to_string()),
    ]);
    cfg.extra_body = HashMap::from([
        ("service_tier".to_string(), json!("flex")),
        ("temperature".to_string(), json!(9.0)),
        ("!top_p".to_string(), json!(0.2)),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![cfg]).await;

    // OpenAI Chat passthrough path.
    let (status, body) = call_json(
        &state,
        Method::POST,
        "/v1/chat/completions",
        json!({
            "model": "m",
            "messages": [{ "role": "user", "content": "hi" }],
            "temperature": 0.4,
            "top_p": 0.8
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["model"], "m");
    {
        let seen = seen.lock().await;
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].auth, "Bearer custom-auth");
        assert_eq!(seen[0].trace, "trace-1");
        assert_eq!(seen[0].body["service_tier"], "flex");
        // Existing top-level fields win unless the extra key starts with `!`.
        assert_eq!(seen[0].body["temperature"], 0.4);
        assert_eq!(seen[0].body["top_p"], 0.2);
    }

    // Cross-protocol path: Anthropic inbound -> OpenAI upstream.
    let (status, body) = call_json(
        &state,
        Method::POST,
        "/v1/messages",
        json!({
            "model": "m",
            "max_tokens": 32,
            "messages": [{ "role": "user", "content": "hi" }]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["type"], "message");
    let seen = seen.lock().await;
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1].auth, "Bearer custom-auth");
    assert_eq!(seen[1].trace, "trace-1");
    assert_eq!(seen[1].body["service_tier"], "flex");
    assert_eq!(seen[1].body["top_p"], 0.2);
}

#[tokio::test]
async fn key_pool_rotates_round_robin_and_fails_over_on_key_errors() {
    let hits: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let hits_route = hits.clone();
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| {
            let hits = hits_route.clone();
            async move {
                let auth = req
                    .headers()
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                hits.lock().await.push(auth.clone());
                match auth.as_str() {
                    "Bearer key-a" => (
                        StatusCode::TOO_MANY_REQUESTS,
                        axum::Json(json!({ "error": { "message": "rate limited" } })),
                    )
                        .into_response(),
                    "Bearer key-b" => (
                        StatusCode::UNAUTHORIZED,
                        axum::Json(json!({ "error": { "message": "invalid key" } })),
                    )
                        .into_response(),
                    "Bearer key-c" => axum::Json(completion_json("ok")).into_response(),
                    _ => (
                        StatusCode::BAD_REQUEST,
                        axum::Json(json!({ "error": { "message": "unknown key" } })),
                    )
                        .into_response(),
                }
            }
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let mut cfg = provider("pool", &base_url);
    cfg.api_keys = vec![
        "key-a".to_string(),
        "key-b".to_string(),
        "key-c".to_string(),
    ];
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![cfg]).await;

    for i in 0..4 {
        let payload = json!({
            "model": "m",
            "messages": [{ "role": "user", "content": format!("hi {i}") }]
        });
        let (status, body) = call_json(&state, Method::POST, "/v1/chat/completions", payload).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    // After request 1, key-a (429) and key-b (401) are resting, so later
    // requests go straight to key-c instead of probing the failed keys again.
    assert_eq!(
        *hits.lock().await,
        vec![
            "Bearer key-a",
            "Bearer key-b",
            "Bearer key-c",
            "Bearer key-c",
            "Bearer key-c",
            "Bearer key-c",
        ]
    );
}

#[tokio::test]
async fn client_errors_do_not_rotate_to_other_keys() {
    let hits: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let hits_route = hits.clone();
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| {
            let hits = hits_route.clone();
            async move {
                let auth = req
                    .headers()
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                hits.lock().await.push(auth.clone());
                if auth == "Bearer key-good" {
                    return axum::Json(completion_json("ok")).into_response();
                }
                (
                    StatusCode::BAD_REQUEST,
                    axum::Json(json!({ "error": { "message": "bad request" } })),
                )
                    .into_response()
            }
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let mut cfg = provider("strict", &base_url);
    cfg.api_keys = vec!["key-bad".to_string(), "key-good".to_string()];
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![cfg]).await;

    let (status, body) = call_json(
        &state,
        Method::POST,
        "/v1/chat/completions",
        json!({
            "model": "m",
            "messages": [{ "role": "user", "content": "hi" }]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(*hits.lock().await, vec!["Bearer key-bad"]);
}

#[tokio::test]
async fn provider_form_extended_fields_roundtrip_and_id_edit() {
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), Vec::new()).await;

    let (status, created) = call_json(
        &state,
        Method::POST,
        "/api/providers",
        json!({
            "id": "deepseek.demo",
            "name": "DeepSeek",
            "protocol": "openai",
            "baseUrl": "https://api.deepseek.com/v1",
            "baseUrls": {
                "openai": "https://api.deepseek.com/v1",
                "anthropic": "https://api.deepseek.com/anthropic",
                "responses": "",
                "gemini": "https://generativelanguage.googleapis.com"
            },
            "apiKeys": ["sk-one"],
            "models": ["deepseek-chat", "deepseek-reasoner"],
            "availableModels": ["deepseek-chat", "deepseek-reasoner", "deepseek-coder"],
            "modelMap": { "deepseek-v3": "deepseek-chat" },
            "modelSettings": {
                "deepseek-chat": {
                    "contextWindow": 128000,
                    "maxOutput": 8192,
                    "priceInput": 0.28,
                    "priceOutput": 0.42,
                    "inputTypes": ["text"],
                    "capabilities": ["tools", "tools", "reasoning"],
                    "reasoningEfforts": ["low", "high"]
                }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["id"], "deepseek.demo");
    assert_eq!(
        created["baseUrls"]["anthropic"],
        "https://api.deepseek.com/anthropic"
    );
    assert_eq!(created["baseUrl"], "https://api.deepseek.com/v1");
    assert_eq!(
        created["availableModels"],
        json!(["deepseek-chat", "deepseek-reasoner", "deepseek-coder"])
    );
    assert_eq!(created["modelMap"]["deepseek-v3"], "deepseek-chat");
    assert_eq!(
        created["modelSettings"]["deepseek-chat"]["capabilities"],
        json!(["tools", "reasoning"])
    );

    let (status, updated) = call_json(
        &state,
        Method::PUT,
        "/api/providers/deepseek.demo",
        json!({
            "id": "deepseek.renamed",
            "name": "DeepSeek Renamed",
            "baseUrl": "https://api.deepseek.com/v1",
            "baseUrls": {
                "openai": "https://api.deepseek.com/v1",
                "anthropic": "https://api.deepseek.com/anthropic-proxy"
            },
            "availableModels": [
                "deepseek-chat",
                "deepseek-reasoner",
                "deepseek-coder",
                "deepseek-v4"
            ],
            "modelSettings": {
                "deepseek-reasoner": {
                    "contextWindow": 128000,
                    "maxOutput": 32768,
                    "priceInput": 0.55,
                    "priceOutput": 2.19,
                    "inputTypes": ["text"],
                    "capabilities": ["reasoning"],
                    "reasoningEfforts": ["low", "medium", "high"]
                }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["id"], "deepseek.renamed");
    assert_eq!(
        updated["baseUrls"]["anthropic"],
        "https://api.deepseek.com/anthropic-proxy"
    );
    assert_eq!(
        updated["availableModels"],
        json!([
            "deepseek-chat",
            "deepseek-reasoner",
            "deepseek-coder",
            "deepseek-v4"
        ])
    );
    assert!(updated["modelSettings"].get("deepseek-chat").is_none());
    assert_eq!(
        updated["modelSettings"]["deepseek-reasoner"]["maxOutput"],
        32768
    );

    let cfg = state.config_snapshot().await;
    let saved = cfg
        .providers
        .iter()
        .find(|provider| provider.id == "deepseek.renamed")
        .unwrap();
    assert_eq!(
        saved.base_urls.get("anthropic").unwrap(),
        "https://api.deepseek.com/anthropic-proxy"
    );
    assert_eq!(
        saved.model_settings["deepseek-reasoner"].max_output,
        Some(32768)
    );
    assert_eq!(
        saved.available_models,
        vec![
            "deepseek-chat".to_string(),
            "deepseek-reasoner".to_string(),
            "deepseek-coder".to_string(),
            "deepseek-v4".to_string()
        ]
    );

    let (status, other) = call_json(
        &state,
        Method::POST,
        "/api/providers",
        json!({
            "id": "taken",
            "name": "Taken",
            "protocol": "openai",
            "baseUrl": "https://example.com/v1"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{other}");

    let (status, conflict) = call_json(
        &state,
        Method::PUT,
        "/api/providers/deepseek.renamed",
        json!({ "id": "taken" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");

    let (status, invalid_id) = call_json(
        &state,
        Method::POST,
        "/api/providers",
        json!({
            "id": "Bad ID",
            "name": "Bad",
            "protocol": "openai",
            "baseUrl": "https://example.com/v1"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid_id}");

    let (status, invalid_settings) = call_json(
        &state,
        Method::POST,
        "/api/providers",
        json!({
            "id": "bad-settings",
            "name": "Bad Settings",
            "protocol": "openai",
            "baseUrl": "https://example.com/v1",
            "modelSettings": {
                "m": { "priceInput": -1.0 }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid_settings}");
}

#[tokio::test]
async fn proxy_uses_client_identity_passthrough_preset_and_custom_header() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_route = seen.clone();
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| {
            let seen = seen_route.clone();
            async move {
                let ua = req
                    .headers()
                    .get(header::USER_AGENT)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                seen.lock().await.push(ua);
                axum::Json(completion_json("hello"))
            }
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![provider("p1", &base_url)]).await;
    let key = state
        .config_snapshot()
        .await
        .gateway
        .api_key
        .unwrap_or_default();

    async fn proxy_call(state: &AppState, key: &str, ua: &str) -> StatusCode {
        let request = Request::builder()
            .method(Method::POST)
            .uri("/v1/chat/completions")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::USER_AGENT, ua)
            .body(Body::from(
                json!({
                    "model": "m",
                    "messages": [{ "role": "user", "content": "hi" }]
                })
                .to_string(),
            ))
            .unwrap();
        let response = agentx_gateway::router(state.clone())
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let _ = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        status
    }

    // Default: forward the caller's own User-Agent.
    assert_eq!(
        proxy_call(&state, &key, "claude-cli/2.9.9 (external, cli)").await,
        StatusCode::OK
    );
    assert_eq!(
        seen.lock().await.last().map(String::as_str),
        Some("claude-cli/2.9.9 (external, cli)")
    );

    // Fixed preset overrides the caller's User-Agent and survives API round-trips.
    let (status, updated) = call_json(
        &state,
        Method::PUT,
        "/api/providers/p1",
        json!({ "clientIdentity": "codex" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["clientIdentity"], "codex");
    assert_eq!(
        proxy_call(&state, &key, "custom-caller/1.0").await,
        StatusCode::OK
    );
    assert_eq!(
        seen.lock().await.last().map(String::as_str),
        agentx_core::ClientIdentity::Codex.user_agent()
    );

    // An explicit custom User-Agent header takes precedence over the identity preset.
    let (status, updated) = call_json(
        &state,
        Method::PUT,
        "/api/providers/p1",
        json!({ "headers": { "User-Agent": "custom-relay/1.0" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(
        proxy_call(&state, &key, "claude-cli/2.9.9 (external, cli)").await,
        StatusCode::OK
    );
    assert_eq!(
        seen.lock().await.last().map(String::as_str),
        Some("custom-relay/1.0")
    );
}

#[tokio::test]
async fn model_client_identity_overrides_provider_identity_in_proxy() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_route = seen.clone();
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| {
            let seen = seen_route.clone();
            async move {
                let ua = req
                    .headers()
                    .get(header::USER_AGENT)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                seen.lock().await.push(ua);
                axum::Json(completion_json("hello"))
            }
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let dir = tempfile::tempdir().unwrap();
    let mut p = provider("p1", &base_url);
    p.model_settings.insert(
        "m".into(),
        ModelSettings {
            client_identity: Some(agentx_core::ClientIdentity::ClaudeCode),
            ..Default::default()
        },
    );
    let state = make_state(dir.path(), vec![p]).await;
    let key = state
        .config_snapshot()
        .await
        .gateway
        .api_key
        .unwrap_or_default();

    // The management API keeps and returns the per-model override.
    let (status, updated) = call_json(
        &state,
        Method::PUT,
        "/api/providers/p1",
        json!({
            "clientIdentity": "codex",
            "modelSettings": {
                "m": { "clientIdentity": "claude-code" }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["clientIdentity"], "codex");
    assert_eq!(updated["modelSettings"]["m"]["clientIdentity"], "claude-code");
    assert_eq!(
        state.config_snapshot().await.providers[0].model_settings["m"].client_identity,
        Some(agentx_core::ClientIdentity::ClaudeCode)
    );

    async fn proxy_call(state: &AppState, key: &str, model: &str) -> StatusCode {
        let request = Request::builder()
            .method(Method::POST)
            .uri("/v1/chat/completions")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::USER_AGENT, "custom-caller/1.0")
            .body(Body::from(
                json!({
                    "model": model,
                    "messages": [{ "role": "user", "content": "hi" }]
                })
                .to_string(),
            ))
            .unwrap();
        let response = agentx_gateway::router(state.clone())
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let _ = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        status
    }

    // Model-level override wins over the provider-level identity.
    assert_eq!(proxy_call(&state, &key, "m").await, StatusCode::OK);
    assert_eq!(
        seen.lock().await.last().map(String::as_str),
        agentx_core::ClientIdentity::ClaudeCode.user_agent()
    );
    // Same provider, alias for the overridden model also uses the override.
    let (status, updated) = call_json(
        &state,
        Method::PUT,
        "/api/providers/p1",
        json!({ "modelMap": { "m-alias": "m" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(proxy_call(&state, &key, "m-alias").await, StatusCode::OK);
    assert_eq!(
        seen.lock().await.last().map(String::as_str),
        agentx_core::ClientIdentity::ClaudeCode.user_agent()
    );
    // A model without an override falls back to the provider-level identity.
    let (status, updated) = call_json(
        &state,
        Method::PUT,
        "/api/providers/p1",
        json!({ "models": ["m", "m2"] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(proxy_call(&state, &key, "m2").await, StatusCode::OK);
    assert_eq!(
        seen.lock().await.last().map(String::as_str),
        agentx_core::ClientIdentity::Codex.user_agent()
    );
}
use axum::response::IntoResponse;

#[tokio::test]
async fn usage_records_capture_agent_account_and_stream_first_token() {
    let sse = concat!(
        "data: {\"id\":\"chatcmpl-test\",\"object\":\"chat.completion.chunk\",\"created\":0,\"model\":\"up-model\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"hi\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chatcmpl-test\",\"object\":\"chat.completion.chunk\",\"created\":0,\"model\":\"up-model\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2,\"total_tokens\":5}}\n\n",
        "data: [DONE]\n\n"
    );
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| async move {
            let bytes = axum::body::to_bytes(req.into_body(), 1 << 20)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            if body.get("stream").and_then(Value::as_bool).unwrap_or(false) {
                axum::response::Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/event-stream")
                    .body(Body::from(sse))
                    .unwrap()
                    .into_response()
            } else {
                axum::Json(completion_json("hello")).into_response()
            }
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![provider("p1", &base_url)]).await;
    let key = state
        .config_snapshot()
        .await
        .gateway
        .api_key
        .unwrap_or_default();

    let non_stream = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {key}"))
        .header(header::USER_AGENT, "claude-cli/2.1.0")
        .body(Body::from(
            json!({
                "model": "m",
                "reasoning_effort": "high",
                "messages": [{ "role": "user", "content": "hi" }]
            })
            .to_string(),
        ))
        .unwrap();
    let response = agentx_gateway::router(state.clone())
        .oneshot(non_stream)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let _ = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let raw = tokio::fs::read_to_string(dir.path().join("usage.jsonl"))
        .await
        .unwrap();
    let record: Value = serde_json::from_str(raw.lines().last().unwrap()).unwrap();
    assert_eq!(record["agent"], "Claude Code");
    assert_eq!(record["account"], "密钥 #1");
    assert_eq!(record["reasoningEffort"], "high");
    assert_eq!(record["stream"], false);
    assert!(record.get("firstTokenMs").is_none());

    let stream_request = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {key}"))
        .header(header::USER_AGENT, "codex_cli_rs/0.1.0")
        .body(Body::from(
            json!({
                "model": "m",
                "stream": true,
                "reasoning_effort": "low",
                "messages": [{ "role": "user", "content": "hi" }]
            })
            .to_string(),
        ))
        .unwrap();
    let response = agentx_gateway::router(state.clone())
        .oneshot(stream_request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let _ = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let mut stream_record: Option<Value> = None;
    for _ in 0..40 {
        let raw = tokio::fs::read_to_string(dir.path().join("usage.jsonl"))
            .await
            .unwrap();
        if let Some(line) = raw.lines().last() {
            let value: Value = serde_json::from_str(line).unwrap();
            if value["stream"] == true {
                stream_record = Some(value);
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let stream_record = stream_record.expect("stream usage record");
    assert_eq!(stream_record["agent"], "Codex");
    assert_eq!(stream_record["account"], "密钥 #1");
    assert_eq!(stream_record["reasoningEffort"], "low");
    assert!(stream_record["firstTokenMs"].is_number());
}

#[tokio::test]
async fn finalize_failures_rotate_to_the_next_key() {
    let hits: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let hits_route = hits.clone();
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| {
            let hits = hits_route.clone();
            async move {
                let auth = req
                    .headers()
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                hits.lock().await.push(auth.clone());
                if auth == "Bearer key-bad" {
                    return (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "application/json")],
                        "not valid json",
                    )
                        .into_response();
                }
                axum::Json(completion_json("ok")).into_response()
            }
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let mut cfg = provider("finalize-failover", &base_url);
    cfg.api_keys = vec!["key-bad".to_string(), "key-good".to_string()];
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![cfg]).await;

    let (status, body) = call_json(
        &state,
        Method::POST,
        "/v1/chat/completions",
        json!({
            "model": "m",
            "messages": [{ "role": "user", "content": "hi" }]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        *hits.lock().await,
        vec!["Bearer key-bad", "Bearer key-good"]
    );
}

#[tokio::test]
async fn rate_limit_headers_are_relayed_with_upstream_errors() {
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            (
                StatusCode::TOO_MANY_REQUESTS,
                [
                    (header::RETRY_AFTER, "7"),
                    (
                        header::HeaderName::from_static("x-ratelimit-remaining-requests"),
                        "0",
                    ),
                ],
                axum::Json(json!({ "error": { "message": "slow down" } })),
            )
                .into_response()
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let cfg = provider("rate-limited", &base_url);
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![cfg]).await;

    let key = state
        .config_snapshot()
        .await
        .gateway
        .api_key
        .unwrap_or_default();
    let request = Request::builder()
        .method(Method::POST)
        .uri("/v1/chat/completions")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {key}"))
        .body(Body::from(
            json!({
                "model": "m",
                "messages": [{ "role": "user", "content": "hi" }]
            })
            .to_string(),
        ))
        .unwrap();
    let response = agentx_gateway::router(state)
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("7")
    );
    assert_eq!(
        response
            .headers()
            .get("x-ratelimit-remaining-requests")
            .and_then(|v| v.to_str().ok()),
        Some("0")
    );
}

#[tokio::test]
async fn refused_optional_fields_retry_and_are_remembered_per_provider() {
    let bodies: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let bodies_route = bodies.clone();
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| {
            let bodies = bodies_route.clone();
            async move {
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                bodies.lock().await.push(body.clone());
                if body.get("store").is_some() {
                    return (
                        StatusCode::BAD_REQUEST,
                        axum::Json(json!({
                            "error": {
                                "message": "Unsupported parameter: 'store' is not supported with this model.",
                                "type": "invalid_request_error",
                                "param": "store",
                                "code": "unsupported_parameter"
                            }
                        })),
                    )
                        .into_response();
                }
                axum::Json(completion_json("ok")).into_response()
            }
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let cfg = provider("optional-fields", &base_url);
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![cfg]).await;

    let payload = json!({
        "model": "m",
        "messages": [{ "role": "user", "content": "hi" }],
        "store": false,
        "metadata": { "trace": "abc" }
    });
    let (status, body) = call_json(
        &state,
        Method::POST,
        "/v1/chat/completions",
        payload.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    {
        let seen = bodies.lock().await;
        assert_eq!(seen.len(), 2);
        assert!(seen[0].get("store").is_some());
        assert!(
            seen[1].get("store").is_none(),
            "refused field should be removed on retry"
        );
        assert_eq!(
            seen[1]["metadata"]["trace"], "abc",
            "other optional fields stay"
        );
    }

    // The capability is cached: the next request omits `store` up front.
    let (status, body) = call_json(&state, Method::POST, "/v1/chat/completions", payload).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let seen = bodies.lock().await;
    assert_eq!(seen.len(), 3);
    assert!(seen[2].get("store").is_none());
    assert_eq!(seen[2]["metadata"]["trace"], "abc");
}

#[tokio::test]
async fn invalid_optional_field_values_are_not_dropped_or_cached() {
    let bodies: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let bodies_route = bodies.clone();
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| {
            let bodies = bodies_route.clone();
            async move {
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20)
                    .await
                    .unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                bodies.lock().await.push(body);
                (
                    StatusCode::BAD_REQUEST,
                    axum::Json(json!({
                        "error": { "message": "'1.5' is not supported for 'temperature'" }
                    })),
                )
                    .into_response()
            }
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let cfg = provider("invalid-value", &base_url);
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![cfg]).await;

    let payload = json!({
        "model": "m",
        "messages": [{ "role": "user", "content": "hi" }],
        "temperature": 1.5
    });
    for _ in 0..2 {
        let (status, _) = call_json(
            &state,
            Method::POST,
            "/v1/chat/completions",
            payload.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let seen = bodies.lock().await;
    assert_eq!(seen.len(), 2, "must not retry without the field");
    assert!(seen.iter().all(|body| body.get("temperature").is_some()));
}
