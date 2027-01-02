//! End-to-end outbound security guard tests against a local mock upstream.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agentx_config::{AppConfig, ProviderConfig, SecurityAction, SecurityConfig};
use agentx_core::Protocol;
use agentx_gateway::AppState;
use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderValue, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tower::ServiceExt;

const TEST_EMAIL: &str = "li.wei@acme-corp.cn";
const TEST_KEY: &str = "sk-proj-1234567890abcdefghij";

fn provider(base_url: &str) -> ProviderConfig {
    ProviderConfig {
        id: "mock".into(),
        name: "Mock".into(),
        protocol: Protocol::OpenAi,
        base_url: base_url.into(),
        base_urls: HashMap::new(),
        auth_mode: agentx_config::AuthMode::ApiKey,
        subscription_kind: None,
        api_keys: vec!["sk-provider-secret".into()],
        accounts: Vec::new(),
        models: vec!["mock-chat".into()],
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

async fn spawn_upstream(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}/v1")
}

async fn make_state(
    dir: &std::path::Path,
    base_url: &str,
    security: SecurityConfig,
) -> (AppState, std::path::PathBuf) {
    let cfg = AppConfig {
        providers: vec![provider(base_url)],
        security,
        ..AppConfig::default()
    };
    let config_path = dir.join("config.json");
    tokio::fs::write(&config_path, serde_json::to_vec_pretty(&cfg).unwrap())
        .await
        .unwrap();
    let usage_path = dir.join("usage.jsonl");
    let state = AppState::load(config_path, usage_path.clone())
        .await
        .unwrap();
    (state, usage_path)
}

async fn call(state: &AppState, body: Value) -> (StatusCode, Vec<u8>) {
    let key = state
        .config_snapshot()
        .await
        .gateway
        .api_key
        .unwrap_or_default();
    let mut req = Request::post("/v1/chat/completions")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    req.headers_mut().insert(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {key}")).unwrap(),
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

fn enabled_security() -> SecurityConfig {
    SecurityConfig {
        enabled: true,
        ..Default::default()
    }
}

fn usage_details_text(usage_path: &std::path::Path) -> String {
    let dir = usage_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("usage-details");
    let mut out = String::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Ok(text) = std::fs::read_to_string(entry.path()) {
                out.push_str(&text);
            }
        }
    }
    out
}

#[tokio::test]
async fn masks_request_and_restores_placeholder_in_response_and_usage() {
    let received: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
    let received_clone = Arc::clone(&received);
    let upstream = Router::new()
        .route(
            "/v1/chat/completions",
            post(move |State(()): State<()>, Json(body): Json<Value>| {
                let received = Arc::clone(&received_clone);
                async move {
                    *received.lock().unwrap() = Some(body.clone());
                    let content = body["messages"][0]["content"].as_str().unwrap_or_default();
                    let reply = format!("vendor saw: {content}");
                    Json(json!({
                        "id": "chatcmpl-1",
                        "object": "chat.completion",
                        "created": 0,
                        "model": "mock-chat",
                        "choices": [{
                            "index": 0,
                            "message": { "role": "assistant", "content": reply },
                            "finish_reason": "stop"
                        }],
                        "usage": { "prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5 }
                    }))
                }
            }),
        )
        .with_state(());
    let base_url = spawn_upstream(upstream).await;
    let dir = tempfile::tempdir().unwrap();
    let (state, usage_path) = make_state(dir.path(), &base_url, enabled_security()).await;

    let (status, body) = call(
        &state,
        json!({
            "model": "mock-chat",
            "messages": [{ "role": "user", "content": format!("key {TEST_KEY} mail {TEST_EMAIL}") }]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let sent = received
        .lock()
        .unwrap()
        .clone()
        .expect("upstream got request");
    let sent_text = sent["messages"][0]["content"].as_str().unwrap();
    assert!(!sent_text.contains(TEST_KEY));
    assert!(!sent_text.contains(TEST_EMAIL));
    assert!(sent_text.contains("{{API_KEY_"));
    assert!(sent_text.contains("{{EMAIL_"));

    let response: Value = serde_json::from_slice(&body).unwrap();
    let content = response["choices"][0]["message"]["content"]
        .as_str()
        .unwrap();
    assert!(
        content.contains(TEST_KEY),
        "response should restore key: {content}"
    );
    assert!(
        content.contains(TEST_EMAIL),
        "response should restore email: {content}"
    );

    let usage_raw = std::fs::read_to_string(&usage_path).unwrap();
    let record: Value = serde_json::from_str(usage_raw.lines().last().unwrap()).unwrap();
    assert_eq!(record["security"]["masked"], 2);
    assert!(!usage_raw.contains(TEST_KEY));
    assert!(!usage_raw.contains(TEST_EMAIL));
    let details = usage_details_text(&usage_path);
    assert!(!details.is_empty(), "request diagnostics should be persisted");
    assert!(!details.contains(TEST_KEY), "diagnostics leaked API key: {details}");
    assert!(!details.contains(TEST_EMAIL), "diagnostics leaked email: {details}");
    assert!(details.contains("{{API_KEY_"));
}

#[tokio::test]
async fn streams_restore_placeholder_split_across_sse_events() {
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(|Json(body): Json<Value>| async move {
            let content = body["messages"][0]["content"].as_str().unwrap_or_default();
            let marker = content
                .split_once("key ")
                .and_then(|(_, rest)| rest.split_once(' '))
                .map(|(token, _)| token.to_string())
                .unwrap_or_default();
            let split = (marker.len() / 2).max(1);
            let (left, right) = marker.split_at(split);
            let chunks = [
                json!({"id":"1","object":"chat.completion.chunk","choices":[{"index":0,"delta":{"role":"assistant","content": format!("vendor echo {left}")},"finish_reason":null}]}),
                json!({"id":"1","object":"chat.completion.chunk","choices":[{"index":0,"delta":{"content": format!("{right} done")},"finish_reason":null}]}),
                json!({"id":"1","object":"chat.completion.chunk","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}),
            ];
            let mut sse = String::new();
            for chunk in chunks {
                sse.push_str(&format!("data: {chunk}\n\n"));
            }
            sse.push_str("data: [DONE]\n\n");
            Response::builder()
                .header(header::CONTENT_TYPE, "text/event-stream")
                .body(Body::from(sse))
                .unwrap()
                .into_response()
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let dir = tempfile::tempdir().unwrap();
    let (state, _) = make_state(dir.path(), &base_url, enabled_security()).await;

    let (status, body) = call(
        &state,
        json!({
            "model": "mock-chat",
            "stream": true,
            "messages": [{ "role": "user", "content": format!("key {TEST_KEY} end") }]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let text = String::from_utf8_lossy(&body);
    assert!(
        !text.contains("{{API_KEY_"),
        "placeholder leaked in stream: {text}"
    );
    assert!(
        text.contains(&format!("vendor echo {TEST_KEY} done")) || text.contains(TEST_KEY),
        "expected restored key in SSE: {text}"
    );
    let restored = text.replace("\\n", "");
    assert!(
        restored.contains(&format!("{TEST_KEY} done")),
        "split placeholder should be restored across events: {text}"
    );
}

#[tokio::test]
async fn block_rejects_before_upstream_and_records_audit() {
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = Arc::clone(&hits);
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(_body): Json<Value>| {
            let hits = Arc::clone(&hits_clone);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                Json(json!({"error":"should not be called"}))
            }
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let dir = tempfile::tempdir().unwrap();
    let mut security = enabled_security();
    security.personal_action = SecurityAction::Block;
    let (state, usage_path) = make_state(dir.path(), &base_url, security).await;

    let (status, body) = call(
        &state,
        json!({
            "model": "mock-chat",
            "messages": [{ "role": "user", "content": format!("mail me at {TEST_EMAIL}") }]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let text = String::from_utf8_lossy(&body);
    assert!(text.contains("EMAIL"), "{text}");
    assert!(
        !text.contains(TEST_EMAIL),
        "error must not leak raw value: {text}"
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "blocked request must not reach upstream"
    );
    let usage_raw = std::fs::read_to_string(&usage_path).unwrap();
    let record: Value = serde_json::from_str(usage_raw.lines().last().unwrap()).unwrap();
    assert_eq!(record["status"], 403);
    assert_eq!(record["security"]["blocked"], 1);
    assert!(!usage_raw.contains(TEST_EMAIL));
    let details = usage_details_text(&usage_path);
    assert!(!details.is_empty(), "blocked request diagnostics should be persisted");
    assert!(!details.contains(TEST_EMAIL), "blocked details leaked email: {details}");
}

#[tokio::test]
async fn security_settings_api_validates_and_preview_works() {
    let dir = tempfile::tempdir().unwrap();
    let upstream = Router::new().route("/v1/chat/completions", post(|| async { Json(json!({})) }));
    let base_url = spawn_upstream(upstream).await;
    let (state, _) = make_state(dir.path(), &base_url, SecurityConfig::default()).await;
    let app = agentx_gateway::router(state);

    let body = json!({
        "enabled": true,
        "maskSecrets": true,
        "maskPersonal": false,
        "maskCode": false,
        "secretsAction": "mask",
        "personalAction": "warn",
        "codeAction": "warn",
        "customWords": ["Nightjar"],
        "wordsAnyCase": true,
        "wordsWhole": false,
        "customRules": [],
        "allowlist": [],
        "skippedProviders": [],
        "codeMaxFiles": 50,
        "codeMaxBytes": 2097152
    });
    let resp = app
        .clone()
        .oneshot(
            Request::put("/api/security")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let saved: Value = serde_json::from_slice(
        &axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(saved["enabled"], true);
    assert_eq!(saved["customWords"][0], "Nightjar");

    let preview = json!({"text": format!("deploy Nightjar with {TEST_KEY} and {TEST_EMAIL}")});
    let resp = app
        .clone()
        .oneshot(
            Request::post("/api/security/preview")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(preview.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let result: Value = serde_json::from_slice(
        &axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    let output = result["output"].as_str().unwrap();
    assert!(output.contains("{{CUSTOM_WORD_"));
    assert!(output.contains("{{API_KEY_"));
    assert!(!output.contains(TEST_KEY));
    assert!(
        output.contains(TEST_EMAIL),
        "personal masking is off in draft"
    );
    assert_eq!(result["masked"], 2);

    // Bad custom regex is rejected without changing saved config.
    let mut bad = body;
    bad["customRules"] = json!([{ "kind": "Bad", "prefix": "", "regex": "[unclosed" }]);
    let resp = app
        .oneshot(
            Request::put("/api/security")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(bad.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}
