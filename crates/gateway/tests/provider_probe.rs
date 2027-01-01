//! Provider probing endpoints: draft model discovery and connectivity tests.

use std::collections::HashMap;

use agentx_config::{AppConfig, ProviderConfig};
use agentx_core::Protocol;
use agentx_gateway::AppState;
use axum::body::Body;
use axum::extract::Request;
use axum::http::{header, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tower::ServiceExt;

fn saved_provider(id: &str, protocol: Protocol, base_url: &str) -> ProviderConfig {
    ProviderConfig {
        id: id.to_string(),
        name: id.to_string(),
        protocol,
        base_url: base_url.to_string(),
        base_urls: HashMap::new(),
        auth_mode: agentx_config::AuthMode::ApiKey,
        subscription_kind: None,
        api_keys: vec!["sk-test".to_string()],
        accounts: Vec::new(),
        models: vec!["gpt-test".to_string()],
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

async fn spawn_upstream() -> String {
    let app = Router::new()
        .route(
            "/oai/v1/models",
            get(|req: Request| async move {
                if req.headers().get("authorization").and_then(|v| v.to_str().ok())
                    != Some("Bearer sk-test")
                {
                    return (StatusCode::UNAUTHORIZED, "bad auth").into_response();
                }
                axum::Json(json!({ "data": [{ "id": "gpt-test" }, { "id": "gpt-test-mini" }] }))
                    .into_response()
            }),
        )
        .route(
            "/oai/v1/chat/completions",
            post(|req: Request| async move {
                if req.headers().get("authorization").and_then(|v| v.to_str().ok())
                    != Some("Bearer sk-test")
                {
                    return (StatusCode::UNAUTHORIZED, "bad auth").into_response();
                }
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(body.get("model").and_then(Value::as_str), Some("gpt-test"));
                axum::Json(json!({
                    "id": "chatcmpl-test",
                    "object": "chat.completion",
                    "model": "gpt-test",
                    "choices": [{ "index": 0, "message": { "role": "assistant", "content": "pong" }, "finish_reason": "stop" }]
                }))
                .into_response()
            }),
        )
        .route(
            "/res/v1/models",
            get(|req: Request| async move {
                if req.headers().get("authorization").and_then(|v| v.to_str().ok())
                    != Some("Bearer sk-test")
                {
                    return (StatusCode::UNAUTHORIZED, "bad auth").into_response();
                }
                axum::Json(json!({ "data": [{ "id": "resp-test" }] })).into_response()
            }),
        )
        .route(
            "/res/v1/responses",
            post(|req: Request| async move {
                if req.headers().get("authorization").and_then(|v| v.to_str().ok())
                    != Some("Bearer sk-test")
                {
                    return (StatusCode::UNAUTHORIZED, "bad auth").into_response();
                }
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(body.get("input").and_then(Value::as_str), Some("ping"));
                axum::Json(json!({ "id": "resp-test", "object": "response", "status": "completed", "output": [] }))
                    .into_response()
            }),
        )
        .route(
            "/ant/v1/models",
            get(|req: Request| async move {
                let key_ok = req.headers().get("x-api-key").and_then(|v| v.to_str().ok())
                    == Some("sk-test");
                let version_ok = req
                    .headers()
                    .get("anthropic-version")
                    .and_then(|v| v.to_str().ok())
                    == Some("2023-06-01");
                if !key_ok || !version_ok {
                    return (StatusCode::UNAUTHORIZED, "bad auth").into_response();
                }
                axum::Json(json!({ "data": [{ "id": "claude-test", "display_name": "Claude Test" }] }))
                    .into_response()
            }),
        )
        .route(
            "/ant/v1/messages",
            post(|req: Request| async move {
                if req.headers().get("x-api-key").and_then(|v| v.to_str().ok()) != Some("sk-test") {
                    return (StatusCode::UNAUTHORIZED, "bad auth").into_response();
                }
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(body.get("max_tokens").and_then(Value::as_u64), Some(16));
                axum::Json(json!({
                    "id": "msg-test",
                    "type": "message",
                    "role": "assistant",
                    "model": "claude-test",
                    "content": [{ "type": "text", "text": "pong" }],
                    "stop_reason": "end_turn",
                    "usage": { "input_tokens": 1, "output_tokens": 1 }
                }))
                .into_response()
            }),
        )
        .route(
            "/gem/v1beta/models",
            get(|req: Request| async move {
                if req.headers().get("x-goog-api-key").and_then(|v| v.to_str().ok())
                    != Some("sk-test")
                {
                    return (StatusCode::UNAUTHORIZED, "bad auth").into_response();
                }
                assert_eq!(req.uri().query(), Some("pageSize=1000"));
                axum::Json(json!({
                    "models": [
                        { "name": "models/gemini-test", "supportedGenerationMethods": ["generateContent"] },
                        { "name": "models/text-embedding-004", "supportedGenerationMethods": ["embedContent"] }
                    ]
                }))
                .into_response()
            }),
        )
        .route(
            "/gem/v1beta/models/gemini-test:generateContent",
            post(|req: Request| async move {
                if req.headers().get("x-goog-api-key").and_then(|v| v.to_str().ok())
                    != Some("sk-test")
                {
                    return (StatusCode::UNAUTHORIZED, "bad auth").into_response();
                }
                axum::Json(json!({ "candidates": [] })).into_response()
            }),
        )
        .route(
            "/gen/v1/chat/completions",
            post(|req: Request| async move {
                if req.headers().get("authorization").and_then(|v| v.to_str().ok())
                    != Some("Bearer sk-test")
                {
                    return (StatusCode::UNAUTHORIZED, "bad auth").into_response();
                }
                axum::Json(json!({
                    "id": "chatcmpl-gen",
                    "object": "chat.completion",
                    "model": "any-model",
                    "choices": [{ "index": 0, "message": { "role": "assistant", "content": "pong" }, "finish_reason": "stop" }]
                }))
                .into_response()
            }),
        )
        .route("/bad/{*rest}", get(unauthorized).post(unauthorized));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

async fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        axum::Json(json!({ "error": { "message": "invalid api key" } })),
    )
        .into_response()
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

async fn call(state: &AppState, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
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

#[tokio::test]
async fn fetch_models_works_for_all_protocols_and_saved_keys() {
    let base = spawn_upstream().await;
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(
        dir.path(),
        vec![saved_provider(
            "saved-oai",
            Protocol::OpenAi,
            &format!("{base}/oai/v1"),
        )],
    )
    .await;

    let cases = [
        (Protocol::OpenAi, format!("{base}/oai/v1"), "gpt-test"),
        (Protocol::Responses, format!("{base}/res/v1"), "resp-test"),
        (Protocol::Anthropic, format!("{base}/ant"), "claude-test"),
        (Protocol::Gemini, format!("{base}/gem"), "gemini-test"),
    ];

    for (protocol, base_url, expected) in cases {
        let (status, body) = call(
            &state,
            Method::POST,
            "/api/providers/models",
            json!({ "protocol": protocol, "baseUrl": base_url, "apiKey": "sk-test" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{protocol:?}: {body}");
        let models = body["models"].as_array().unwrap();
        assert!(
            models.iter().any(|m| m.as_str() == Some(expected)),
            "{protocol:?}: {models:?}"
        );
    }

    // Draft payload with a saved id and no key reuses the stored key.
    let (status, body) = call(
        &state,
        Method::POST,
        "/api/providers/models",
        json!({ "id": "saved-oai", "protocol": "openai", "baseUrl": format!("{base}/oai/v1") }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["models"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m == "gpt-test"));
    let cfg = state.config_snapshot().await;
    let saved = cfg.providers.iter().find(|p| p.id == "saved-oai").unwrap();
    assert!(
        saved.available_models.iter().any(|m| m == "gpt-test"),
        "fetched models must be persisted for the next edit: {:?}",
        saved.available_models
    );

    // Gemini embeddings are filtered out.
    let (_, body) = call(
        &state,
        Method::POST,
        "/api/providers/models",
        json!({ "protocol": "gemini", "baseUrl": format!("{base}/gem"), "apiKey": "sk-test" }),
    )
    .await;
    let models = body["models"].as_array().unwrap();
    assert_eq!(models, &vec![json!("gemini-test")]);
}

#[tokio::test]
async fn fetch_models_reports_upstream_and_validation_errors() {
    let base = spawn_upstream().await;
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), Vec::new()).await;

    let (status, body) = call(
        &state,
        Method::POST,
        "/api/providers/models",
        json!({ "protocol": "openai", "baseUrl": format!("{base}/bad/v1"), "apiKey": "sk-test" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let message = body["error"].as_str().unwrap();
    assert!(message.contains("HTTP 401"), "{message}");
    assert!(message.contains("invalid api key"), "{message}");

    let (status, body) = call(
        &state,
        Method::POST,
        "/api/providers/models",
        json!({ "protocol": "openai", "baseUrl": "ftp://example.com" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("http://"));
}

#[tokio::test]
async fn test_model_probes_all_protocols_and_returns_failure_outcome() {
    let base = spawn_upstream().await;
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(
        dir.path(),
        vec![saved_provider(
            "saved-oai",
            Protocol::OpenAi,
            &format!("{base}/oai/v1"),
        )],
    )
    .await;

    let cases = [
        (Protocol::OpenAi, format!("{base}/oai/v1"), "gpt-test"),
        (Protocol::Responses, format!("{base}/res/v1"), "resp-test"),
        (Protocol::Anthropic, format!("{base}/ant"), "claude-test"),
        (Protocol::Gemini, format!("{base}/gem"), "gemini-test"),
    ];

    for (protocol, base_url, model) in cases {
        let (status, body) = call(
            &state,
            Method::POST,
            "/api/providers/test",
            json!({ "protocol": protocol, "baseUrl": base_url, "apiKey": "sk-test", "model": model }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{protocol:?}: {body}");
        assert_eq!(body["ok"], true, "{protocol:?}: {body}");
        assert_eq!(body["status"], 200, "{protocol:?}: {body}");
        assert_eq!(body["model"], model, "{protocol:?}: {body}");
        assert!(body["latencyMs"].is_u64());
    }

    // Saved key reuse for a draft test.
    let (status, body) = call(
        &state,
        Method::POST,
        "/api/providers/test",
        json!({ "id": "saved-oai", "protocol": "openai", "baseUrl": format!("{base}/oai/v1"), "model": "gpt-test" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);

    // Upstream refusal is a 200 outcome with ok=false and the vendor message.
    let (status, body) = call(
        &state,
        Method::POST,
        "/api/providers/test",
        json!({ "protocol": "openai", "baseUrl": format!("{base}/bad/v1"), "apiKey": "sk-test", "model": "gpt-test" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], false);
    assert_eq!(body["status"], 401);
    assert!(body["error"].as_str().unwrap().contains("invalid api key"));

    // Missing model is a validation error.
    let (status, body) = call(
        &state,
        Method::POST,
        "/api/providers/test",
        json!({ "protocol": "openai", "baseUrl": format!("{base}/oai/v1"), "model": "  " }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("模型"));
}

#[tokio::test]
async fn detect_protocol_uses_catalogs_and_model_probe_fallback() {
    let base = spawn_upstream().await;
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), Vec::new()).await;

    let cases = [
        ("openai", format!("{base}/oai/v1"), "gpt-test"),
        ("responses", format!("{base}/res/v1"), "resp-test"),
        ("anthropic", format!("{base}/ant"), "claude-test"),
        ("gemini", format!("{base}/gem"), "gemini-test"),
    ];

    for (expected, base_url, model) in cases {
        let (status, body) = call(
            &state,
            Method::POST,
            "/api/providers/detect",
            json!({ "baseUrl": base_url, "apiKey": "sk-test" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{expected}: {body}");
        assert_eq!(body["detected"], expected, "{expected}: {body}");
        assert_eq!(body["model"], model, "{expected}: {body}");
        assert!(body["results"].as_array().is_some_and(|r| !r.is_empty()));
    }

    // No catalog answered, but a model hint lets generation probes decide.
    let (status, body) = call(
        &state,
        Method::POST,
        "/api/providers/detect",
        json!({
            "baseUrl": format!("{base}/gen/v1"),
            "apiKey": "sk-test",
            "model": "any-model"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["detected"], "openai", "{body}");
    let results = body["results"].as_array().unwrap();
    assert_eq!(results.len(), 4);
    assert_eq!(results[0]["ok"], true);
    assert_eq!(results[1]["ok"], false);

    // Everything unauthorized yields detected=null with failure reasons.
    let (status, body) = call(
        &state,
        Method::POST,
        "/api/providers/detect",
        json!({ "baseUrl": format!("{base}/bad/v1"), "apiKey": "sk-test" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["detected"].is_null(), "{body}");
    let results = body["results"].as_array().unwrap();
    assert_eq!(results.len(), 3);
    assert!(results.iter().all(|r| r["ok"] == false));
    assert!(results[0]["error"].as_str().unwrap().contains("401"));
}

#[tokio::test]
async fn fetch_models_merges_every_key_and_test_model_falls_back_to_next_key() {
    let app = Router::new()
        .route(
            "/v1/models",
            get(|req: Request| async move {
                match req
                    .headers()
                    .get("authorization")
                    .and_then(|value| value.to_str().ok())
                {
                    Some("Bearer sk-a") => axum::Json(json!({
                        "data": [{ "id": "gpt-a" }, { "id": "gpt-image-1" }]
                    }))
                    .into_response(),
                    Some("Bearer sk-b") => axum::Json(json!({
                        "data": [{ "id": "gpt-a" }, { "id": "gpt-b" }]
                    }))
                    .into_response(),
                    _ => unauthorized().await,
                }
            }),
        )
        .route(
            "/v1/chat/completions",
            post(|req: Request| async move {
                if req
                    .headers()
                    .get("authorization")
                    .and_then(|value| value.to_str().ok())
                    != Some("Bearer sk-b")
                {
                    return unauthorized().await;
                }
                axum::Json(json!({
                    "id": "chatcmpl-multi",
                    "object": "chat.completion",
                    "model": "gpt-b",
                    "choices": [{ "index": 0, "message": { "role": "assistant", "content": "pong" }, "finish_reason": "stop" }]
                }))
                .into_response()
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let base = format!("http://{addr}/v1");
    let mut provider = saved_provider("multi-key", Protocol::OpenAi, &base);
    provider.api_keys = vec!["sk-a".to_string(), "sk-b".to_string()];
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![provider]).await;

    let (status, body) = call(
        &state,
        Method::POST,
        "/api/providers/models",
        json!({ "id": "multi-key", "protocol": "openai", "baseUrl": base }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["models"], json!(["gpt-a", "gpt-image-1", "gpt-b"]));

    let (status, body) = call(
        &state,
        Method::POST,
        "/api/providers/test",
        json!({ "id": "multi-key", "protocol": "openai", "baseUrl": base, "model": "gpt-b" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true, "{body}");
}
