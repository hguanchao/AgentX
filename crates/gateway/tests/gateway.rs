//! End-to-end tests against local mock upstreams (never hit external network).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use agentx_config::{AppConfig, ProviderConfig};
use agentx_core::Protocol;
use agentx_gateway::AppState;
use axum::body::Body;
use axum::http::{header, HeaderValue, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tower::ServiceExt;

fn sample_provider(id: &str, base_url: &str) -> ProviderConfig {
    ProviderConfig {
        id: id.to_string(),
        name: id.to_string(),
        protocol: Protocol::OpenAi,
        base_url: base_url.to_string(),
        base_urls: HashMap::new(),
        auth_mode: agentx_config::AuthMode::ApiKey,
        subscription_kind: None,
        api_keys: vec!["sk-secret-1234567890".to_string()],
        accounts: Vec::new(),
        models: vec!["deepseek-chat".to_string()],
        available_models: Vec::new(),
        model_map: HashMap::from([("client-alias".to_string(), "upstream-model".to_string())]),
        model_settings: HashMap::new(),
        enabled: true,
        accent: "#6E73F7".to_string(),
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

async fn make_state(dir: &std::path::Path, cfg: AppConfig) -> (AppState, std::path::PathBuf) {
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

async fn call(state: &AppState, mut req: Request<Body>) -> (StatusCode, Vec<u8>) {
    let key = state
        .config_snapshot()
        .await
        .gateway
        .api_key
        .unwrap_or_default();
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

async fn auth_client(state: &AppState) -> reqwest::Client {
    let key = state
        .config_snapshot()
        .await
        .gateway
        .api_key
        .unwrap_or_default();
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::AUTHORIZATION,
        format!("Bearer {key}").parse().unwrap(),
    );
    reqwest::Client::builder()
        .default_headers(headers)
        .build()
        .unwrap()
}

#[tokio::test]
async fn health_and_provider_crud_never_expose_api_key() {
    let dir = tempfile::tempdir().unwrap();
    let (state, _) = make_state(dir.path(), AppConfig::default()).await;

    let (status, body) = call(
        &state,
        Request::get("/api/health").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["status"],
        "ok"
    );

    let create_body = json!({
        "name": "Demo",
        "protocol": "openai",
        "baseUrl": "http://127.0.0.1:9999/v1",
        "apiKey": "sk-live-abcdef123456",
        "models": ["m1", "m2"]
    });
    let (status, body) = call(
        &state,
        Request::post("/api/providers")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(create_body.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let raw_str = String::from_utf8(body.clone()).unwrap();
    assert!(
        !raw_str.contains("sk-live-abcdef123456"),
        "raw key leaked: {raw_str}"
    );
    let created: Value = serde_json::from_slice(&body).unwrap();
    let id = created["id"].as_str().unwrap();
    assert_eq!(created["models"], 2);
    assert_eq!(created["hasApiKey"], true);

    // Toggle off via PATCH.
    let (status, body) = call(
        &state,
        Request::patch(format!("/api/providers/{id}/enabled"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "enabled": false }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["enabled"],
        false
    );

    // Delete provider.
    let (status, _) = call(
        &state,
        Request::delete(format!("/api/providers/{id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn non_stream_maps_model_and_rewrites_response_model() {
    let seen_model = Arc::new(tokio::sync::Mutex::new(String::new()));
    let seen_auth = Arc::new(tokio::sync::Mutex::new(String::new()));

    let seen_m = seen_model.clone();
    let seen_a = seen_auth.clone();
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| {
            let seen_m = seen_m.clone();
            let seen_a = seen_a.clone();
            async move {
                let auth = req
                    .headers()
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                *seen_a.lock().await = auth;
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                let v: Value = serde_json::from_slice(&bytes).unwrap();
                *seen_m.lock().await = v["model"].as_str().unwrap().to_string();
                axum::Json(json!({
                    "id": "chatcmpl-1",
                    "object": "chat.completion",
                    "model": "upstream-model",
                    "choices": [{ "index": 0, "message": { "role": "assistant", "content": "hello" }, "finish_reason": "stop" }],
                    "usage": { "prompt_tokens": 12, "completion_tokens": 5, "total_tokens": 17 }
                }))
            }
        }),
    );
    let base_url = spawn_upstream(upstream).await;

    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        providers: vec![sample_provider("primary", &base_url)],
        ..AppConfig::default()
    };
    let (state, usage_path) = make_state(dir.path(), cfg).await;

    let payload = json!({
        "model": "client-alias",
        "messages": [{ "role": "user", "content": "hi" }],
        "temperature": 0.3
    });
    let (status, body) = call(
        &state,
        Request::post("/v1/chat/completions")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap(),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(seen_model.lock().await.as_str(), "upstream-model");
    assert_eq!(
        seen_auth.lock().await.as_str(),
        "Bearer sk-secret-1234567890"
    );

    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["model"], "client-alias");

    // Usage recorded on disk.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let log = tokio::fs::read_to_string(&usage_path).await.unwrap();
    assert!(
        log.contains("\"totalTokens\":17"),
        "unexpected usage log: {log}"
    );
    let record: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    let request_id = record["requestId"].as_str().expect("request id recorded");
    let (status, body) = call(
        &state,
        Request::get(format!("/api/usage/requests/{request_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let detail = serde_json::from_slice::<Value>(&body).unwrap()["detail"].clone();
    assert_eq!(detail["responseStatus"], 200);
    assert_eq!(detail["stream"], false);
    assert!(detail["upstreamUrl"]
        .as_str()
        .unwrap()
        .ends_with("/v1/chat/completions"));
    assert!(detail["requestBody"]
        .as_str()
        .unwrap()
        .contains("\"model\":\"upstream-model\""));
    assert!(detail["responseBody"]
        .as_str()
        .unwrap()
        .contains("\"content\":\"hello\""));
    let upstream_headers = detail["upstreamHeaders"].as_array().unwrap();
    assert!(upstream_headers
        .iter()
        .any(|h| h["name"] == "authorization" && h["value"] == "Bearer ••••••••"));
    assert!(!body_string(&detail).contains("sk-secret-1234567890"));
    let inbound_headers = detail["inboundHeaders"].as_array().unwrap();
    assert!(inbound_headers
        .iter()
        .any(|h| h["name"] == "authorization" && h["value"] == "Bearer ••••••••"));
}

fn body_string(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

#[tokio::test]
async fn retriable_errors_fall_back_to_next_provider_but_client_errors_do_not() {
    let calls_primary = Arc::new(AtomicUsize::new(0));
    let calls_other = Arc::new(AtomicUsize::new(0));

    let c1 = calls_primary.clone();
    let c2 = calls_other.clone();
    let app = Router::new()
        .route(
            "/fail/v1/chat/completions",
            post(move || {
                c1.fetch_add(1, Ordering::SeqCst);
                async { (StatusCode::INTERNAL_SERVER_ERROR, "boom").into_response() }
            }),
        )
        .route(
            "/bad/v1/chat/completions",
            post(|| async {
                (
                    StatusCode::BAD_REQUEST,
                    r#"{"error":"bad request"}"#,
                )
                    .into_response()
            }),
        )
        .route(
            "/ok/v1/chat/completions",
            post(move || {
                c2.fetch_add(1, Ordering::SeqCst);
                async {
                    axum::Json(json!({
                        "model": "up2",
                        "choices": [{ "index": 0, "message": { "role": "assistant", "content": "hello" }, "finish_reason": "stop" }],
                        "usage": { "prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2 }
                    }))
                }
            }),
        );
    let base = spawn_upstream(app).await;

    let dir = tempfile::tempdir().unwrap();
    let primary = sample_provider("primary", &base.replace("/v1", "/fail/v1"));
    let other = sample_provider("other", &base.replace("/v1", "/ok/v1"));
    let mut bad = sample_provider("bad", &base.replace("/v1", "/bad/v1"));
    bad.models = vec!["bad-model".into()];

    let cfg = AppConfig {
        providers: vec![primary, other, bad],
        ..AppConfig::default()
    };
    let (state, _) = make_state(dir.path(), cfg).await;

    let payload =
        json!({ "model": "deepseek-chat", "messages": [{ "role": "user", "content": "hi" }] });
    let (status, _) = call(
        &state,
        Request::post("/v1/chat/completions")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap(),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(calls_primary.load(Ordering::SeqCst), 1);
    assert_eq!(calls_other.load(Ordering::SeqCst), 1);

    // The failed primary credential is resting, so the next request skips it.
    let (status, _) = call(
        &state,
        Request::post("/v1/chat/completions")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(calls_primary.load(Ordering::SeqCst), 1);
    assert_eq!(calls_other.load(Ordering::SeqCst), 2);

    // A non-retriable client error (400) is returned directly without fallback.
    let (status, _) = call(
        &state,
        Request::post("/v1/chat/completions")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "model": "bad-model", "messages": [{ "role": "user", "content": "hi" }] })
                    .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(calls_other.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn streams_sse_and_rewrites_model_in_chunks() {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            let body = concat!(
                ": keepalive\n\n",
                "data: {\"id\":\"c1\",\"model\":\"up-stream\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hel\"}}]}\n\n",
                "data: {\"id\":\"c1\",\"model\":\"up-stream\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\"}}]}\n\n",
                "data: {\"id\":\"c1\",\"model\":\"up-stream\",\"choices\":[],\"usage\":{\"prompt_tokens\":8,\"completion_tokens\":3,\"total_tokens\":11}}\n\n",
                "data: [DONE]\n\n"
            );
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/event-stream")
                .body(Body::from(body))
                .unwrap()
        }),
    );
    let base = spawn_upstream(app).await;

    let dir = tempfile::tempdir().unwrap();
    let mut p = sample_provider("s1", &base);
    p.models = vec!["alias".to_string()];
    let cfg = AppConfig {
        providers: vec![p],
        ..AppConfig::default()
    };
    let (state, usage_path) = make_state(dir.path(), cfg).await;

    // Use a real TCP socket so SSE streaming works (oneshot buffers full body fine too).
    let addr = {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv_state = state.clone();
        tokio::spawn(async move {
            axum::serve(listener, agentx_gateway::router(srv_state))
                .await
                .unwrap();
        });
        addr
    };

    let client = auth_client(&state).await;
    let resp = client
        .post(format!("http://{addr}/v1/chat/completions"))
        .json(&json!({ "model": "alias", "messages": [{ "role": "user", "content": "hi" }], "stream": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .contains("text/event-stream"));

    let text = resp.text().await.unwrap();
    assert!(text.contains(": keepalive"), "comment line lost: {text}");
    assert_eq!(
        text.matches("data: [DONE]").count(),
        1,
        "DONE count mismatch: {text}"
    );
    assert!(
        text.contains("\"model\":\"alias\""),
        "model not rewritten: {text}"
    );
    assert!(!text.contains("up-stream"), "upstream model leaked: {text}");
    assert!(text.contains("Hel") && text.contains("lo"));

    // Stream usage task records asynchronously; poll briefly.
    let mut found = false;
    for _ in 0..40 {
        if let Ok(log) = tokio::fs::read_to_string(&usage_path).await {
            if log.contains("\"totalTokens\":11") {
                found = true;
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(found, "stream usage was not recorded");
    let log = tokio::fs::read_to_string(&usage_path).await.unwrap();
    let record: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    let request_id = record["requestId"].as_str().expect("request id recorded");
    let (status, body) = call(
        &state,
        Request::get(format!("/api/usage/requests/{request_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let detail = serde_json::from_slice::<Value>(&body).unwrap()["detail"].clone();
    assert_eq!(detail["stream"], true);
    assert_eq!(detail["responseStatus"], 200);
    assert!(detail["responseBody"].as_str().unwrap().contains("Hel"));
    assert!(detail["requestBody"]
        .as_str()
        .unwrap()
        .contains("\"stream\":true"));
    assert!(!body_string(&detail).contains("sk-secret-1234567890"));
}

#[tokio::test]
async fn cache_tokens_are_recorded_in_usage_log_and_summary() {
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post(|| async {
                axum::Json(json!({
                    "id": "chatcmpl-cache",
                    "object": "chat.completion",
                    "model": "up-cache",
                    "choices": [{
                        "index": 0,
                        "message": { "role": "assistant", "content": "ok" },
                        "finish_reason": "stop"
                    }],
                    "usage": {
                        "prompt_tokens": 100,
                        "completion_tokens": 10,
                        "total_tokens": 110,
                        "prompt_tokens_details": { "cached_tokens": 60 }
                    }
                }))
            }),
        )
        .route(
            "/v1/messages",
            post(|| async {
                let body = concat!(
                    "event: message_start\n",
                    "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_cache\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"up-claude\",\"content\":[],\"usage\":{\"input_tokens\":40,\"output_tokens\":1,\"cache_read_input_tokens\":50,\"cache_creation_input_tokens\":10}}}\n\n",
                    "event: content_block_start\n",
                    "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                    "event: content_block_delta\n",
                    "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n\n",
                    "event: content_block_stop\n",
                    "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                    "event: message_delta\n",
                    "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":10}}\n\n",
                    "event: message_stop\n",
                    "data: {\"type\":\"message_stop\"}\n\n",
                );
                Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/event-stream")
                    .body(Body::from(body))
                    .unwrap()
            }),
        );
    let base = spawn_upstream(app).await;

    let mut openai = sample_provider("openai-cache", &base);
    openai.models = vec!["gpt-cache".to_string()];
    let mut anthropic = sample_provider("anthropic-cache", &base);
    anthropic.protocol = Protocol::Anthropic;
    anthropic.models = vec!["claude-cache".to_string()];
    let cfg = AppConfig {
        providers: vec![openai, anthropic],
        ..AppConfig::default()
    };

    let dir = tempfile::tempdir().unwrap();
    let (state, usage_path) = make_state(dir.path(), cfg).await;

    let (status, _) = call(
        &state,
        Request::post("/v1/chat/completions")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "model": "gpt-cache",
                    "messages": [{ "role": "user", "content": "hi" }]
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let addr = {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv_state = state.clone();
        tokio::spawn(async move {
            axum::serve(listener, agentx_gateway::router(srv_state))
                .await
                .unwrap();
        });
        addr
    };
    let client = auth_client(&state).await;
    let resp = client
        .post(format!("http://{addr}/v1/messages"))
        .json(&json!({
            "model": "claude-cache",
            "max_tokens": 32,
            "stream": true,
            "messages": [{ "role": "user", "content": "hi" }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let _ = resp.text().await.unwrap();

    let summary_path = format!("http://{addr}/api/usage?range=all");
    let mut summary: Option<Value> = None;
    for _ in 0..80 {
        let body: Value = reqwest::get(&summary_path)
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if body["totalRequests"] == 2 {
            summary = Some(body);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let summary = summary.expect("usage summary did not reach 2 requests");
    assert_eq!(summary["promptTokens"], 200);
    assert_eq!(summary["completionTokens"], 20);
    assert_eq!(summary["cacheReadTokens"], 110);
    assert_eq!(summary["cacheWriteTokens"], 10);

    let raw = tokio::fs::read_to_string(&usage_path).await.unwrap();
    assert!(raw.contains("\"cacheReadTokens\":60"), "{raw}");
    assert!(raw.contains("\"cacheReadTokens\":50"), "{raw}");
    assert!(raw.contains("\"cacheWriteTokens\":10"), "{raw}");
}
