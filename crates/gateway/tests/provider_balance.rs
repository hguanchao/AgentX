//! Relay balance lookups: new-api quota conversion, sub2api wallet and caching.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use agentx_config::{AppConfig, AuthMode, ProviderConfig};
use agentx_core::Protocol;
use agentx_gateway::AppState;
use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tower::ServiceExt;

fn provider(id: &str, base_url: &str) -> ProviderConfig {
    ProviderConfig {
        id: id.to_string(),
        name: id.to_string(),
        protocol: Protocol::OpenAi,
        base_url: base_url.to_string(),
        base_urls: HashMap::new(),
        auth_mode: AuthMode::ApiKey,
        subscription_kind: None,
        api_keys: vec!["sk-relay".to_string()],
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

async fn get_json(state: &AppState, uri: &str) -> (StatusCode, Value) {
    let key = state
        .config_snapshot()
        .await
        .gateway
        .api_key
        .unwrap_or_default();
    let request = Request::builder()
        .method("GET")
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {key}"))
        .body(Body::from(""))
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

async fn spawn(router: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn reads_new_api_and_sub2api_balances_and_caches_them() {
    async fn new_api(State(hits): State<Arc<AtomicUsize>>, headers: HeaderMap) -> (StatusCode, Json<Value>) {
        hits.fetch_add(1, Ordering::SeqCst);
        if headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())
            != Some("Bearer sk-relay")
        {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "success": false, "message": "bad key" })),
            );
        }
        (
            StatusCode::OK,
            Json(json!({
                "code": true,
                "message": "ok",
                "data": {
                    "object": "token_usage",
                    "total_available": 1094440000i64,
                    "unlimited_quota": false
                }
            })),
        )
    }
    let new_api_hits = Arc::new(AtomicUsize::new(0));
    let new_api_origin = spawn(
        Router::new()
            .route("/api/usage/token", get(new_api))
            .with_state(new_api_hits.clone()),
    )
    .await;

    async fn sub2api(
        State(hits): State<Arc<AtomicUsize>>,
        headers: HeaderMap,
    ) -> (StatusCode, Json<Value>) {
        hits.fetch_add(1, Ordering::SeqCst);
        if headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())
            != Some("Bearer sk-relay")
        {
            return (StatusCode::UNAUTHORIZED, Json(json!({ "message": "bad key" })));
        }
        (
            StatusCode::OK,
            Json(json!({ "mode": "quota_limited", "remaining": 230.82 })),
        )
    }
    let sub2api_hits = Arc::new(AtomicUsize::new(0));
    let sub2api_origin = spawn(
        Router::new()
            .route("/v1/usage", get(sub2api))
            .with_state(sub2api_hits.clone()),
    )
    .await;

    let dir = tempfile::tempdir().unwrap();
    let state = make_state(
        dir.path(),
        vec![
            provider("new-api-relay", &format!("{new_api_origin}/v1")),
            provider("sub2api-relay", &format!("{sub2api_origin}/v1")),
        ],
    )
    .await;

    let (status, body) = get_json(&state, "/api/providers/balances").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let balances = body["balances"].as_object().unwrap();
    assert_eq!(balances.len(), 2, "{body}");

    let new_api = &balances["new-api-relay"];
    assert_eq!(new_api["source"], "new-api");
    assert!((new_api["amountUsd"].as_f64().unwrap() - 2188.88).abs() < 1e-6);
    assert!(new_api["updatedAtMs"].as_i64().unwrap() > 0);

    let sub2api = &balances["sub2api-relay"];
    assert_eq!(sub2api["source"], "sub2api");
    assert!((sub2api["amountUsd"].as_f64().unwrap() - 230.82).abs() < 1e-6);

    // Each relay answered one query; the second read comes from the cache.
    assert_eq!(new_api_hits.load(Ordering::SeqCst), 1);
    assert_eq!(sub2api_hits.load(Ordering::SeqCst), 1);

    let (status, again) = get_json(&state, "/api/providers/balances").await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again, body);
    assert_eq!(new_api_hits.load(Ordering::SeqCst), 1);
    assert_eq!(sub2api_hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn skips_subscription_providers_and_hosts_without_balance() {
    let dir = tempfile::tempdir().unwrap();
    let mut sub = provider("sub", "https://relay.example/v1");
    sub.auth_mode = AuthMode::Subscription;
    sub.subscription_kind = Some(agentx_auth::SubscriptionKind::ClaudeCode);
    sub.api_keys.clear();
    let state = make_state(dir.path(), vec![sub]).await;

    let (status, body) = get_json(&state, "/api/providers/balances").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["balances"], json!({}));
}
