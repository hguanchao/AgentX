//! Integration coverage for P2 protocol mappings, native passthrough and
//! session affinity. All upstreams are local mock servers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use agentx_config::{AppConfig, ProviderConfig};
use agentx_core::Protocol;
use agentx_gateway::AppState;
use axum::body::Body;
use axum::extract::Path;
use axum::http::{header, Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tower::ServiceExt;

fn provider(id: &str, protocol: Protocol, base_url: &str, api_key: &str) -> ProviderConfig {
    ProviderConfig {
        id: id.to_string(),
        name: id.to_string(),
        protocol,
        base_url: base_url.to_string(),
        base_urls: HashMap::new(),
        auth_mode: agentx_config::AuthMode::ApiKey,
        subscription_kind: None,
        api_keys: vec![api_key.to_string()],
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
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 22)
        .await
        .unwrap();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

async fn call_text(state: &AppState, uri: &str, body: Value) -> (StatusCode, String) {
    let key = state
        .config_snapshot()
        .await
        .gateway
        .api_key
        .unwrap_or_default();
    let request = Request::builder()
        .method(Method::POST)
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
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 22)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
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
async fn anthropic_same_protocol_preserves_raw_fields_and_rewrites_model() {
    let seen: Arc<Mutex<Value>> = Arc::new(Mutex::new(Value::Null));
    let seen_route = seen.clone();
    let upstream = Router::new().route(
        "/v1/messages",
        post(move |req: Request<Body>| {
            let seen = seen_route.clone();
            async move {
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20)
                    .await
                    .unwrap();
                *seen.lock().await = serde_json::from_slice(&bytes).unwrap();
                axum::Json(json!({
                    "id": "msg_1",
                    "type": "message",
                    "role": "assistant",
                    "model": "up-model",
                    "content": [
                        { "type": "thinking", "thinking": "deep", "signature": "sig-raw" },
                        { "type": "text", "text": "hello" }
                    ],
                    "stop_reason": "end_turn",
                    "stop_sequence": null,
                    "usage": {
                        "input_tokens": 10,
                        "output_tokens": 4,
                        "cache_read_input_tokens": 6,
                        "cache_creation_input_tokens": 2
                    }
                }))
                .into_response()
            }
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let mut cfg = provider("ant", Protocol::Anthropic, &base_url, "key-ant");
    cfg.model_map = HashMap::from([("client-alias".to_string(), "up-model".to_string())]);
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![cfg]).await;

    let body = json!({
        "model": "client-alias",
        "max_tokens": 2048,
        "stream": false,
        "thinking": { "type": "enabled", "budget_tokens": 1024 },
        "system": [{ "type": "text", "text": "sys", "cache_control": { "type": "ephemeral" } }],
        "metadata": { "user_id": "u1" },
        "messages": [{
            "role": "user",
            "content": [
                { "type": "text", "text": "hi", "cache_control": { "type": "ephemeral" } },
                { "type": "image", "source": { "type": "url", "url": "https://example.com/a.png" } }
            ]
        }]
    });
    let (status, response) = call_json(&state, Method::POST, "/v1/messages", body).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(response["model"], "client-alias");
    assert_eq!(response["content"][0]["signature"], "sig-raw");

    let forwarded = seen.lock().await.clone();
    assert_eq!(forwarded["model"], "up-model");
    assert_eq!(forwarded["thinking"]["budget_tokens"], 1024);
    assert_eq!(forwarded["system"][0]["cache_control"]["type"], "ephemeral");
    assert_eq!(forwarded["metadata"]["user_id"], "u1");
    assert_eq!(
        forwarded["messages"][0]["content"][0]["cache_control"]["type"],
        "ephemeral"
    );
    assert_eq!(
        forwarded["messages"][0]["content"][1]["source"]["url"],
        "https://example.com/a.png"
    );
}

#[tokio::test]
async fn responses_same_protocol_preserves_reasoning_and_cache_fields() {
    let seen: Arc<Mutex<Value>> = Arc::new(Mutex::new(Value::Null));
    let seen_route = seen.clone();
    let upstream = Router::new().route(
        "/v1/responses",
        post(move |req: Request<Body>| {
            let seen = seen_route.clone();
            async move {
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                *seen.lock().await = serde_json::from_slice(&bytes).unwrap();
                axum::Json(json!({
                    "id": "resp_1",
                    "object": "response",
                    "status": "completed",
                    "model": "up-model",
                    "output": [
                        {
                            "type": "reasoning",
                            "id": "rs_1",
                            "summary": [{ "type": "summary_text", "text": "step" }],
                            "encrypted_content": "enc-123"
                        },
                        {
                            "type": "message",
                            "id": "msg_1",
                            "status": "completed",
                            "role": "assistant",
                            "content": [{ "type": "output_text", "text": "done", "annotations": [] }]
                        }
                    ],
                    "usage": { "input_tokens": 12, "output_tokens": 3, "total_tokens": 15 }
                }))
                .into_response()
            }
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let mut cfg = provider("res", Protocol::Responses, &base_url, "key-res");
    cfg.model_map = HashMap::from([("client-alias".to_string(), "up-model".to_string())]);
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![cfg]).await;

    let body = json!({
        "model": "client-alias",
        "input": [{
            "role": "user",
            "content": [
                { "type": "input_text", "text": "look" },
                { "type": "input_image", "image_url": "https://example.com/a.jpg", "detail": "high" }
            ]
        }],
        "reasoning": { "effort": "high", "summary": "auto" },
        "include": ["reasoning.encrypted_content"],
        "previous_response_id": "resp_prev",
        "store": false,
        "prompt_cache_key": "conv-1",
        "prompt_cache_retention": "24h",
        "stream": false
    });
    let (status, response) = call_json(&state, Method::POST, "/v1/responses", body).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(response["model"], "client-alias");
    assert_eq!(response["output"][0]["encrypted_content"], "enc-123");

    let forwarded = seen.lock().await.clone();
    assert_eq!(forwarded["model"], "up-model");
    assert_eq!(forwarded["reasoning"]["effort"], "high");
    assert_eq!(forwarded["include"][0], "reasoning.encrypted_content");
    assert_eq!(forwarded["previous_response_id"], "resp_prev");
    assert_eq!(forwarded["store"], false);
    assert_eq!(forwarded["prompt_cache_key"], "conv-1");
    assert_eq!(forwarded["prompt_cache_retention"], "24h");
    assert_eq!(
        forwarded["input"][0]["content"][1]["image_url"],
        "https://example.com/a.jpg"
    );
}

#[tokio::test]
async fn anthropic_stream_passthrough_keeps_signature_and_rewrites_model() {
    let upstream = Router::new().route(
        "/v1/messages",
        post(|| async {
            let body = concat!(
                "event: message_start\n",
                "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_s\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"up-model\",\"content\":[],\"usage\":{\"input_tokens\":10,\"output_tokens\":0,\"cache_read_input_tokens\":5}}}\n\n",
                "event: content_block_start\n",
                "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\",\"signature\":\"\"}}\n\n",
                "event: content_block_delta\n",
                "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hmm\"}}\n\n",
                "event: content_block_delta\n",
                "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig-stream\"}}\n\n",
                "event: content_block_stop\n",
                "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                "event: message_delta\n",
                "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":5}}\n\n",
                "event: message_stop\n",
                "data: {\"type\":\"message_stop\"}\n\n"
            );
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/event-stream")
                .body(Body::from(body))
                .unwrap()
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let mut cfg = provider("ant", Protocol::Anthropic, &base_url, "key-ant");
    cfg.model_map = HashMap::from([("client-alias".to_string(), "up-model".to_string())]);
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![cfg]).await;

    let body = json!({
        "model": "client-alias",
        "max_tokens": 1024,
        "stream": true,
        "thinking": { "type": "enabled", "budget_tokens": 1024 },
        "messages": [{ "role": "user", "content": "hi" }]
    });
    let (status, raw) = call_text(&state, "/v1/messages", body).await;
    assert_eq!(status, StatusCode::OK);
    assert!(raw.contains("event: message_start"), "raw={raw}");
    assert!(
        raw.contains("\"model\":\"client-alias\""),
        "model not rewritten: {raw}"
    );
    assert!(
        raw.contains("\"signature\":\"sig-stream\""),
        "signature lost: {raw}"
    );
    assert!(
        raw.contains("\"thinking\":\"hmm\""),
        "thinking delta lost: {raw}"
    );
}

#[tokio::test]
async fn cross_protocol_images_reasoning_and_cache_hints_map() {
    let openai_seen: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let openai_route = openai_seen.clone();
    let openai_upstream = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| {
            let seen = openai_route.clone();
            async move {
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20)
                    .await
                    .unwrap();
                seen.lock()
                    .await
                    .push(serde_json::from_slice(&bytes).unwrap());
                axum::Json(json!({
                    "id": "chatcmpl-x",
                    "object": "chat.completion",
                    "created": 0,
                    "model": "to-openai",
                    "choices": [{
                        "index": 0,
                        "message": { "role": "assistant", "content": "ok" },
                        "finish_reason": "stop"
                    }],
                    "usage": { "prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5 }
                }))
                .into_response()
            }
        }),
    );
    let gemini_seen: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let gemini_route = gemini_seen.clone();
    let gemini_upstream = Router::new().route(
        "/v1beta/models/{*action}",
        post(move |Path(_action): Path<String>, req: Request<Body>| {
            let seen = gemini_route.clone();
            async move {
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                seen.lock()
                    .await
                    .push(serde_json::from_slice(&bytes).unwrap());
                axum::Json(json!({
                    "candidates": [{
                        "content": { "role": "model", "parts": [{ "text": "ok" }] },
                        "finishReason": "STOP",
                        "index": 0
                    }],
                    "usageMetadata": { "promptTokenCount": 3, "candidatesTokenCount": 2, "totalTokenCount": 5 }
                }))
                .into_response()
            }
        }),
    );

    let responses_seen: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let responses_route = responses_seen.clone();
    let responses_upstream = Router::new().route(
        "/v1/responses",
        post(move |req: Request<Body>| {
            let seen = responses_route.clone();
            async move {
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20)
                    .await
                    .unwrap();
                seen.lock()
                    .await
                    .push(serde_json::from_slice(&bytes).unwrap());
                axum::Json(json!({
                    "id": "resp_x",
                    "object": "response",
                    "status": "completed",
                    "model": "to-responses",
                    "output": [{
                        "type": "message",
                        "id": "msg_x",
                        "status": "completed",
                        "role": "assistant",
                        "content": [{ "type": "output_text", "text": "ok", "annotations": [] }]
                    }],
                    "usage": { "input_tokens": 3, "output_tokens": 2, "total_tokens": 5 }
                }))
                .into_response()
            }
        }),
    );

    let openai_base = spawn_upstream(openai_upstream).await;
    let gemini_base = spawn_upstream(gemini_upstream).await; // .../v1
    let responses_base = spawn_upstream(responses_upstream).await;
    let mut oai_cfg = provider("p-oai", Protocol::OpenAi, &openai_base, "key-oai");
    oai_cfg.models = vec!["to-openai".to_string()];
    let gemini_root = gemini_base.strip_suffix("/v1").unwrap_or(&gemini_base);
    let mut gem_cfg = provider(
        "p-gem",
        Protocol::Gemini,
        &format!("{gemini_root}/v1beta"),
        "key-gem",
    );
    gem_cfg.models = vec!["to-gemini".to_string()];
    let mut res_cfg = provider("p-res", Protocol::Responses, &responses_base, "key-res");
    res_cfg.models = vec!["to-responses".to_string()];
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![oai_cfg, gem_cfg, res_cfg]).await;

    let request = |model: &str| {
        json!({
            "model": model,
            "max_tokens": 2048,
            "thinking": { "type": "enabled", "budget_tokens": 2048 },
            "system": [{ "type": "text", "text": "sys", "cache_control": { "type": "ephemeral" } }],
            "messages": [{
                "role": "user",
                "content": [
                    { "type": "text", "text": "look" },
                    { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "AAAA" } },
                    { "type": "image", "source": { "type": "url", "url": "https://example.com/a.png" } }
                ]
            }]
        })
    };

    let (status, first) =
        call_json(&state, Method::POST, "/v1/messages", request("to-openai")).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    {
        let seen = openai_seen.lock().await;
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0]["model"], "to-openai");
        assert_eq!(seen[0]["reasoning_effort"], "medium");
        let user = &seen[0]["messages"][1];
        assert_eq!(user["role"], "user");
        assert_eq!(user["content"][1]["type"], "image_url");
        assert!(user["content"][1]["image_url"]["url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,"));
        assert_eq!(
            user["content"][2]["image_url"]["url"],
            "https://example.com/a.png"
        );
        assert!(
            seen[0].get("prompt_cache_key").is_none(),
            "third-party OpenAI-compatible endpoints should not receive synthesized prompt_cache_key"
        );
    }

    for _ in 0..2 {
        let (status, res_body) = call_json(
            &state,
            Method::POST,
            "/v1/messages",
            request("to-responses"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{res_body}");
    }
    {
        let seen = responses_seen.lock().await;
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0]["reasoning"]["effort"], "medium");
        let key_a = seen[0]["prompt_cache_key"].as_str().unwrap_or_default();
        let key_b = seen[1]["prompt_cache_key"].as_str().unwrap_or_default();
        assert!(
            !key_a.is_empty(),
            "anthropic cache_control should map to prompt_cache_key"
        );
        assert_eq!(key_a, key_b, "session cache key should stay stable");
        let parts = seen[0]["input"][0]["content"].as_array().unwrap();
        assert!(parts
            .iter()
            .any(|p| p["type"] == "input_image" && p["image_url"] == "https://example.com/a.png"));
    }

    let (status, gem_body) =
        call_json(&state, Method::POST, "/v1/messages", request("to-gemini")).await;
    assert_eq!(status, StatusCode::OK, "{gem_body}");
    let gemini_seen = gemini_seen.lock().await;
    assert_eq!(gemini_seen.len(), 1);
    assert_eq!(
        gemini_seen[0]["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        2048
    );
    let parts = gemini_seen[0]["contents"][0]["parts"].as_array().unwrap();
    assert_eq!(parts[0]["text"], "look");
    assert_eq!(parts[1]["inlineData"]["mimeType"], "image/png");
    assert_eq!(parts[1]["inlineData"]["data"], "AAAA");
    assert_eq!(parts[2]["fileData"]["fileUri"], "https://example.com/a.png");
    assert_eq!(parts[2]["fileData"]["mimeType"], "image/png");
    assert!(
        gemini_seen[0].get("model").is_none(),
        "Gemini body must not carry model: {}",
        gemini_seen[0]
    );
}

#[tokio::test]
async fn session_affinity_sticks_key_pool_and_updates_after_failover() {
    let fail_a = Arc::new(AtomicBool::new(false));
    let hits: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let fail_route = fail_a.clone();
    let hits_route = hits.clone();
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| {
            let fail_a = fail_route.clone();
            let hits = hits_route.clone();
            async move {
                let auth = req
                    .headers()
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                hits.lock().await.push(auth.clone());
                if auth == "Bearer key-a" && fail_a.load(Ordering::SeqCst) {
                    return (
                        StatusCode::TOO_MANY_REQUESTS,
                        axum::Json(json!({ "error": { "message": "rate limited" } })),
                    )
                        .into_response();
                }
                axum::Json(json!({
                    "id": "chatcmpl-aff",
                    "object": "chat.completion",
                    "created": 0,
                    "model": "m",
                    "choices": [{
                        "index": 0,
                        "message": { "role": "assistant", "content": "ok" },
                        "finish_reason": "stop"
                    }],
                    "usage": { "prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2 }
                }))
                .into_response()
            }
        }),
    );
    let base_url = spawn_upstream(upstream).await;
    let mut cfg = provider("pool", Protocol::OpenAi, &base_url, "key-a");
    cfg.api_keys = vec!["key-a".to_string(), "key-b".to_string()];
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path(), vec![cfg]).await;

    let payload = |cache_key: &str| {
        json!({
            "model": "m",
            "messages": [{ "role": "user", "content": "hi" }],
            "prompt_cache_key": cache_key
        })
    };
    for _ in 0..2 {
        let (status, body) = call_json(
            &state,
            Method::POST,
            "/v1/chat/completions",
            payload("sess-1"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, body) = call_json(
        &state,
        Method::POST,
        "/v1/chat/completions",
        payload("sess-2"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    fail_a.store(true, Ordering::SeqCst);
    for _ in 0..2 {
        let (status, body) = call_json(
            &state,
            Method::POST,
            "/v1/chat/completions",
            payload("sess-1"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    assert_eq!(
        *hits.lock().await,
        vec![
            "Bearer key-a",
            "Bearer key-a",
            "Bearer key-b",
            "Bearer key-a",
            "Bearer key-b",
            "Bearer key-b",
        ]
    );
}
