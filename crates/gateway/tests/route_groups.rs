//! 路由组端到端测试：虚拟模型目录、管理 API、顺序回退与轮询。

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use agentx_config::{AppConfig, ProviderConfig, RouteGroupConfig, RouteGroupStrategy};
use agentx_core::Protocol;
use agentx_gateway::AppState;
use axum::body::Body;
use axum::http::{header, HeaderValue, Request, StatusCode};
use axum::routing::post;
use axum::Router;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tower::ServiceExt;

fn provider(id: &str, base_url: &str, models: &[&str]) -> ProviderConfig {
    ProviderConfig {
        id: id.to_string(),
        name: id.to_string(),
        protocol: Protocol::OpenAi,
        base_url: base_url.to_string(),
        base_urls: HashMap::new(),
        auth_mode: agentx_config::AuthMode::ApiKey,
        subscription_kind: None,
        api_keys: vec![format!("sk-{id}-1234567890")],
        accounts: Vec::new(),
        models: models.iter().map(|m| m.to_string()).collect(),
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

async fn spawn_upstream(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}/v1")
}

fn ok_upstream(hits: Arc<AtomicUsize>, seen_models: Arc<tokio::sync::Mutex<Vec<String>>>) -> Router {
    Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| {
            let hits = hits.clone();
            let seen_models = seen_models.clone();
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                seen_models
                    .lock()
                    .await
                    .push(body["model"].as_str().unwrap_or_default().to_string());
                axum::Json(json!({
                    "id": "chatcmpl-1",
                    "object": "chat.completion",
                    "model": "upstream-model",
                    "choices": [{ "index": 0, "message": { "role": "assistant", "content": "hello" }, "finish_reason": "stop" }],
                    "usage": { "prompt_tokens": 12, "completion_tokens": 5, "total_tokens": 17 }
                }))
            }
        }),
    )
}

fn failing_upstream(hits: Arc<AtomicUsize>) -> Router {
    Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let hits = hits.clone();
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    axum::Json(json!({ "error": { "message": "upstream exploded" } })),
                )
            }
        }),
    )
}

async fn make_state(dir: &std::path::Path, cfg: AppConfig) -> AppState {
    let config_path = dir.join("config.json");
    tokio::fs::write(&config_path, serde_json::to_vec_pretty(&cfg).unwrap())
        .await
        .unwrap();
    AppState::load(config_path, dir.join("usage.jsonl"))
        .await
        .unwrap()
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

fn model_ids(body: &[u8]) -> Vec<String> {
    serde_json::from_slice::<Value>(body).unwrap()["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["id"].as_str().map(str::to_string))
        .collect()
}

#[tokio::test]
async fn route_group_crud_and_model_directory() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        providers: vec![
            provider("a", "https://a.example/v1", &["m1"]),
            provider("b", "https://b.example/v1", &["m2"]),
        ],
        ..AppConfig::default()
    };
    let state = make_state(dir.path(), cfg).await;

    let (status, body) = call(&state, Request::get("/v1/models").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!model_ids(&body).iter().any(|id| id.starts_with("group/")));

    let create = json!({
        "id": "fast",
        "name": "快速模型",
        "strategy": "roundRobin",
        "candidates": ["a/m1", "b/m2"]
    });
    let (status, body) = call(
        &state,
        Request::post("/api/route-groups")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(create.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{}", String::from_utf8_lossy(&body));
    let created: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(created["id"], "fast");
    assert_eq!(created["modelId"], "group/fast");
    assert_eq!(created["strategy"], "roundRobin");

    // 重复 ID、非法候选都会被拒绝。
    let (status, _) = call(
        &state,
        Request::post("/api/route-groups")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(create.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = call(
        &state,
        Request::post("/api/route-groups")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "id": "bad", "name": "坏候选", "candidates": ["m1"] }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 模型目录包含虚拟模型。
    let (status, body) = call(&state, Request::get("/v1/models").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(model_ids(&body).contains(&"group/fast".to_string()));

    // 列表与更新。
    let (status, body) = call(
        &state,
        Request::get("/api/route-groups").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap().as_array().unwrap().len(), 1);

    let (status, body) = call(
        &state,
        Request::put("/api/route-groups/fast")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "name": "快速模型（停用）",
                    "enabled": false,
                    "strategy": "order",
                    "candidates": ["b/m2"]
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let updated: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(updated["enabled"], false);
    assert_eq!(updated["strategy"], "order");
    assert_eq!(updated["candidates"], json!(["b/m2"]));

    // 停用后不再出现在模型目录。
    let (_, body) = call(&state, Request::get("/v1/models").body(Body::empty()).unwrap()).await;
    assert!(!model_ids(&body).contains(&"group/fast".to_string()));

    // 删除。
    let (status, _) = call(
        &state,
        Request::delete("/api/route-groups/fast").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(
        &state,
        Request::delete("/api/route-groups/fast").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn route_group_order_falls_back_to_next_candidate() {
    let hits_a = Arc::new(AtomicUsize::new(0));
    let hits_b = Arc::new(AtomicUsize::new(0));
    let base_a = spawn_upstream(failing_upstream(hits_a.clone())).await;
    let seen_b = Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let base_b = spawn_upstream(ok_upstream(hits_b.clone(), seen_b.clone())).await;

    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        providers: vec![
            provider("a", &base_a, &["m1"]),
            provider("b", &base_b, &["m2"]),
        ],
        route_groups: vec![RouteGroupConfig {
            id: "fast".into(),
            name: "快速模型".into(),
            enabled: true,
            strategy: RouteGroupStrategy::Order,
            candidates: vec!["a/m1".into(), "b/m2".into()],
        }],
        ..AppConfig::default()
    };
    let state = make_state(dir.path(), cfg).await;

    let payload = json!({
        "model": "group/fast",
        "messages": [{ "role": "user", "content": "hi" }]
    });
    let (status, body) = call(
        &state,
        Request::post("/v1/chat/completions")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(hits_a.load(Ordering::SeqCst), 1);
    assert_eq!(hits_b.load(Ordering::SeqCst), 1);
    assert_eq!(seen_b.lock().await.as_slice(), &["m2".to_string()]);
    let response: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(response["model"], "group/fast");

    // 路由追踪记录两次尝试：先失败于 a，再回退到 b 成功。
    let (status, body) = call(
        &state,
        Request::get("/api/route-traces").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let traces: Value = serde_json::from_slice(&body).unwrap();
    let trace = &traces[0];
    assert_eq!(trace["requestedModel"], "group/fast");
    assert_eq!(trace["ok"], true);
    assert_eq!(trace["status"], 200);
    let attempts = trace["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0]["providerId"], "a");
    assert_eq!(attempts[0]["ok"], false);
    assert_eq!(attempts[0]["status"], 500);
    assert!(attempts[0]["error"].as_str().unwrap().contains("500"));
    assert_eq!(attempts[1]["providerId"], "b");
    assert_eq!(attempts[1]["ok"], true);
    assert_eq!(attempts[1]["status"], 200);
    assert_eq!(attempts[1]["model"], "m2");
}

#[tokio::test]
async fn route_group_round_robin_rotates_starting_candidate() {
    let hits_a = Arc::new(AtomicUsize::new(0));
    let hits_b = Arc::new(AtomicUsize::new(0));
    let seen_a = Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let seen_b = Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let base_a = spawn_upstream(ok_upstream(hits_a.clone(), seen_a.clone())).await;
    let base_b = spawn_upstream(ok_upstream(hits_b.clone(), seen_b.clone())).await;

    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        providers: vec![
            provider("a", &base_a, &["m1"]),
            provider("b", &base_b, &["m2"]),
        ],
        route_groups: vec![RouteGroupConfig {
            id: "fast".into(),
            name: "快速模型".into(),
            enabled: true,
            strategy: RouteGroupStrategy::RoundRobin,
            candidates: vec!["a/m1".into(), "b/m2".into()],
        }],
        ..AppConfig::default()
    };
    let state = make_state(dir.path(), cfg).await;

    for _ in 0..3 {
        let payload = json!({
            "model": "group/fast",
            "messages": [{ "role": "user", "content": "hi" }]
        });
        let (status, _) = call(
            &state,
            Request::post("/v1/chat/completions")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    assert_eq!(hits_a.load(Ordering::SeqCst), 2);
    assert_eq!(hits_b.load(Ordering::SeqCst), 1);
    assert_eq!(seen_a.lock().await.as_slice(), &["m1".to_string(), "m1".to_string()]);
    assert_eq!(seen_b.lock().await.as_slice(), &["m2".to_string()]);
}

#[tokio::test]
async fn route_group_without_enabled_candidate_fails_clearly() {
    let dir = tempfile::tempdir().unwrap();
    let mut disabled = provider("a", "https://a.example/v1", &["m1"]);
    disabled.enabled = false;
    let cfg = AppConfig {
        providers: vec![disabled],
        route_groups: vec![RouteGroupConfig {
            id: "fast".into(),
            name: "快速模型".into(),
            enabled: true,
            strategy: RouteGroupStrategy::Order,
            candidates: vec!["a/m1".into()],
        }],
        ..AppConfig::default()
    };
    let state = make_state(dir.path(), cfg).await;
    let payload = json!({
        "model": "group/fast",
        "messages": [{ "role": "user", "content": "hi" }]
    });
    let (status, body) = call(
        &state,
        Request::post("/v1/chat/completions")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let message = String::from_utf8_lossy(&body);
    assert!(message.contains("没有可用候选"), "unexpected body: {message}");
}

#[tokio::test]
async fn doctor_reports_configuration_warnings() {
    let dir = tempfile::tempdir().unwrap();
    let mut missing_key = provider("a", "http://127.0.0.1:1/v1", &["m1"]);
    missing_key.api_keys.clear();
    let mut disabled = provider("b", "http://127.0.0.1:1/v1", &["m2"]);
    disabled.enabled = false;
    let cfg = AppConfig {
        providers: vec![missing_key, disabled],
        route_groups: vec![RouteGroupConfig {
            id: "fast".into(),
            name: "快速模型".into(),
            enabled: true,
            strategy: RouteGroupStrategy::Order,
            candidates: vec!["b/m2".into()],
        }],
        ..AppConfig::default()
    };
    let state = make_state(dir.path(), cfg).await;

    let (status, body) = call(
        &state,
        Request::get("/api/doctor").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let report: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(report["status"], "warn");
    assert_eq!(report["gateway"]["running"], false);
    assert_eq!(report["providers"]["enabled"], 1);
    let warnings = report["warnings"].as_array().unwrap();
    assert!(warnings
        .iter()
        .any(|warning| warning.as_str().unwrap().contains("未配置 API Key")));
    assert!(warnings
        .iter()
        .any(|warning| warning.as_str().unwrap().contains("路由组「快速模型」没有可用候选")));
}
