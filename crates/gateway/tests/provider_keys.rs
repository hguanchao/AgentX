//! Saved API key reveal endpoint and in-place key replacement.

use std::collections::HashMap;

use agentx_config::{AppConfig, ProviderConfig};
use agentx_core::Protocol;
use agentx_gateway::AppState;
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

fn provider() -> ProviderConfig {
    ProviderConfig {
        id: "relay".to_string(),
        name: "Relay".to_string(),
        protocol: Protocol::OpenAi,
        base_url: "https://relay.example/v1".to_string(),
        base_urls: HashMap::new(),
        auth_mode: agentx_config::AuthMode::ApiKey,
        subscription_kind: None,
        api_keys: vec!["sk-one-1111".to_string(), "sk-two-2222".to_string()],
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

async fn make_state(dir: &std::path::Path) -> AppState {
    let cfg = AppConfig {
        providers: vec![provider()],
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
    body: Option<Value>,
) -> (StatusCode, Value) {
    let key = state
        .config_snapshot()
        .await
        .gateway
        .api_key
        .unwrap_or_default();
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {key}"));
    let request = match body {
        Some(value) => builder.body(Body::from(value.to_string())).unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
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
async fn reveals_saved_key_and_replaces_it_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path()).await;

    let (status, body) = call_json(&state, Method::GET, "/api/providers/relay/keys/1", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["key"], "sk-two-2222");

    let (status, body) = call_json(&state, Method::GET, "/api/providers/relay/keys/5", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // Replace the first key in place; the second keeps its position.
    let (status, body) = call_json(
        &state,
        Method::PUT,
        "/api/providers/relay",
        Some(json!({
            "updateApiKeys": [{ "index": 1, "key": "  sk-new-3333  " }]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["apiKeyPreviews"],
        json!(["sk-...1111", "sk-...3333"])
    );
    let keys = state.config_snapshot().await.providers[0].api_keys.clone();
    assert_eq!(keys, vec!["sk-one-1111", "sk-new-3333"]);

    let (status, body) = call_json(&state, Method::GET, "/api/providers/relay/keys/1", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["key"], "sk-new-3333");

    // Empty and duplicate replacements are refused before anything is saved.
    let (status, body) = call_json(
        &state,
        Method::PUT,
        "/api/providers/relay",
        Some(json!({ "updateApiKeys": [{ "index": 0, "key": "  " }] })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = call_json(
        &state,
        Method::PUT,
        "/api/providers/relay",
        Some(json!({ "updateApiKeys": [{ "index": 0, "key": "sk-new-3333" }] })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap_or("").contains("重复"));

    // Replacing and removing in one save applies the replacement before removal.
    let (status, body) = call_json(
        &state,
        Method::PUT,
        "/api/providers/relay",
        Some(json!({
            "updateApiKeys": [{ "index": 1, "key": "sk-kept-4444" }],
            "removeApiKeys": [0]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["apiKeyPreviews"], json!(["sk-...4444"]));
}
