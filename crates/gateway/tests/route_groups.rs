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

fn model_missing_upstream() -> Router {
    Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            (
                StatusCode::NOT_FOUND,
                axum::Json(json!({
                    "error": {
                        "code": "model_not_found",
                        "message": "The model `m1` does not exist"
                    }
                })),
            )
        }),
    )
}

#[tokio::test]
async fn deprecated_model_is_delisted_and_group_falls_back() {
    let dir = tempfile::tempdir().unwrap();
    let a_url = spawn_upstream(model_missing_upstream()).await;
    let b_hits = Arc::new(AtomicUsize::new(0));
    let b_seen = Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let b_url = spawn_upstream(ok_upstream(b_hits.clone(), b_seen.clone())).await;
    let cfg = AppConfig {
        providers: vec![
            provider("a", &a_url, &["m1"]),
            provider("b", &b_url, &["m2"]),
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
    let chat = || {
        Request::post("/v1/chat/completions")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap()
    };

    // 首次请求：a 返回模型不存在，临时下架后回退到 b 成功。
    let (status, body) = call(&state, chat()).await;
    assert_eq!(status, StatusCode::OK, "body: {}", String::from_utf8_lossy(&body));
    assert_eq!(b_hits.load(Ordering::SeqCst), 1);

    let (_, body) = call(
        &state,
        Request::get("/api/route-traces").body(Body::empty()).unwrap(),
    )
    .await;
    let traces: Value = serde_json::from_slice(&body).unwrap();
    let attempts = traces[0]["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0]["providerId"], "a");
    assert_eq!(attempts[0]["status"], 404);
    assert_eq!(attempts[1]["providerId"], "b");
    assert_eq!(attempts[1]["ok"], true);

    // 已记录临时下架。
    let (status, body) = call(
        &state,
        Request::get("/api/delisted-models").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let delisted: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(delisted.as_array().unwrap().len(), 1);
    assert_eq!(delisted[0]["providerId"], "a");
    assert_eq!(delisted[0]["upstreamModel"], "m1");
    assert_eq!(delisted[0]["status"], 404);

    // 模型目录隐藏下架模型，但保留仍有可用候选的路由组。
    let (_, body) = call(&state, Request::get("/v1/models").body(Body::empty()).unwrap()).await;
    let ids = model_ids(&body);
    assert!(!ids.iter().any(|id| id == "a/m1"));
    assert!(ids.iter().any(|id| id == "b/m2"));
    assert!(ids.iter().any(|id| id == "group/fast"));

    // 直接请求已下架模型给出明确提示。
    let direct = json!({
        "model": "a/m1",
        "messages": [{ "role": "user", "content": "hi" }]
    });
    let (status, body) = call(
        &state,
        Request::post("/v1/chat/completions")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(direct.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(String::from_utf8_lossy(&body).contains("临时下架"));

    // 再次请求路由组时直接走 b，不再尝试已下架的 a。
    let (status, _) = call(&state, chat()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(b_hits.load(Ordering::SeqCst), 2);
    let (_, body) = call(
        &state,
        Request::get("/api/route-traces").body(Body::empty()).unwrap(),
    )
    .await;
    let traces: Value = serde_json::from_slice(&body).unwrap();
    let attempts = traces[0]["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["providerId"], "b");

    // 体检提示临时下架模型。
    let (_, body) = call(
        &state,
        Request::get("/api/doctor").body(Body::empty()).unwrap(),
    )
    .await;
    let report: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(report["delistedModels"]["count"], 1);
    assert!(report["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| warning.as_str().unwrap().contains("临时下架")));

    // 手动恢复后模型回到目录。
    let restore = json!({ "providerId": "a", "upstreamModel": "m1" });
    let (status, _) = call(
        &state,
        Request::post("/api/delisted-models/restore")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(restore.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = call(&state, Request::get("/v1/models").body(Body::empty()).unwrap()).await;
    assert!(model_ids(&body).iter().any(|id| id == "a/m1"));
    let (_, body) = call(
        &state,
        Request::get("/api/delisted-models").body(Body::empty()).unwrap(),
    )
    .await;
    let delisted: Value = serde_json::from_slice(&body).unwrap();
    assert!(delisted.as_array().unwrap().is_empty());
}

async fn make_state_with_agent_home(dir: &std::path::Path, cfg: AppConfig) -> AppState {
    let config_path = dir.join("config.json");
    tokio::fs::write(&config_path, serde_json::to_vec_pretty(&cfg).unwrap())
        .await
        .unwrap();
    let home = dir.join("agent-home");
    tokio::fs::create_dir_all(&home).await.unwrap();
    AppState::load_with_agent_home(config_path, dir.join("usage.jsonl"), home)
        .await
        .unwrap()
}

#[tokio::test]
async fn agent_profiles_snapshot_drift_apply_and_delete() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        providers: vec![provider("a", "http://127.0.0.1:1/v1", &["m1"])],
        ..AppConfig::default()
    };
    let state = make_state_with_agent_home(dir.path(), cfg).await;

    // 显式条目创建方案：隔离的 Agent 主目录中没有 Codex，漂移状态为 missing。
    let create = json!({
        "name": "写作",
        "entries": [{ "agentId": "codex", "model": "a/m1" }]
    });
    let (status, body) = call(
        &state,
        Request::post("/api/agent-profiles")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(create.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {}", String::from_utf8_lossy(&body));
    let created: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(created["name"], "写作");
    assert_eq!(created["entries"][0]["model"], "a/m1");
    assert_eq!(created["drift"][0]["state"], "missing");
    assert_eq!(created["drifted"], 1);
    assert_eq!(created["inSync"], false);
    let writing_id = created["id"].as_str().unwrap().to_string();

    // 同名冲突。
    let (status, _) = call(
        &state,
        Request::post("/api/agent-profiles")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(create.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // 快照当前配置：没有任何已接入 Agent 时拒绝。
    let (status, body) = call(
        &state,
        Request::post("/api/agent-profiles")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "name": "当前" }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(String::from_utf8_lossy(&body).contains("没有已接入"));

    // 方案引用了不在模型目录中的模型：应用时跳过并说明原因。
    let stale = json!({
        "name": "失效方案",
        "entries": [{ "agentId": "codex", "model": "a/gone" }]
    });
    let (status, body) = call(
        &state,
        Request::post("/api/agent-profiles")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(stale.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let stale_profile: Value = serde_json::from_slice(&body).unwrap();
    let stale_id = stale_profile["id"].as_str().unwrap().to_string();

    let (status, body) = call(
        &state,
        Request::post(&format!("/api/agent-profiles/{stale_id}/apply"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {}", String::from_utf8_lossy(&body));
    let applied: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(applied["applied"], 0);
    assert_eq!(applied["failed"], 1);
    assert_eq!(applied["results"][0]["ok"], false);
    assert!(applied["results"][0]["error"]
        .as_str()
        .unwrap()
        .contains("已不在可用模型目录"));

    // 列表与删除。
    let (_, body) = call(
        &state,
        Request::get("/api/agent-profiles").body(Body::empty()).unwrap(),
    )
    .await;
    let profiles: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(profiles.as_array().unwrap().len(), 2);

    let (status, _) = call(
        &state,
        Request::delete(&format!("/api/agent-profiles/{writing_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &state,
        Request::delete(&format!("/api/agent-profiles/{writing_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn agent_model_scope_limits_catalog_and_switches_hidden_model() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        providers: vec![
            provider("a", "http://127.0.0.1:1/v1", &["m1", "m2"]),
            provider("b", "http://127.0.0.1:1/v1", &["m3"]),
        ],
        ..AppConfig::default()
    };
    let state = make_state_with_agent_home(dir.path(), cfg).await;

    let (status, body) = call(
        &state,
        Request::get("/api/agent-model-scopes").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!({}));

    // 设置可见范围：a/m1 与 b 下全部模型。
    let scope = json!({ "models": ["a/m1", "b/*"] });
    let (status, body) = call(
        &state,
        Request::put("/api/agents/codex/scope")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(scope.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {}", String::from_utf8_lossy(&body));
    let response: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(response["agentId"], "codex");
    assert_eq!(response["models"], json!(["a/m1", "b/*"]));
    assert!(response.get("switchedModel").is_none());
    assert_eq!(
        state.config_snapshot().await.agent_model_scopes["codex"],
        vec!["a/m1".to_string(), "b/*".to_string()]
    );

    // 范围外模型不允许接入或切换。
    let disallowed = json!({ "model": "a/m2" });
    let (status, body) = call(
        &state,
        Request::post("/api/agents/codex/connect")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(disallowed.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(String::from_utf8_lossy(&body).contains("可见范围"));

    // 范围内模型可正常接入。
    let allowed = json!({ "model": "a/m1" });
    let (status, body) = call(
        &state,
        Request::post("/api/agents/codex/connect")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(allowed.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {}", String::from_utf8_lossy(&body));
    let agent: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(agent["connected"], true);
    assert_eq!(agent["model"], "a/m1");

    // 收窄范围后当前模型不可见：自动切换到首个可见模型。
    let narrowed = json!({ "models": ["b/*"] });
    let (status, body) = call(
        &state,
        Request::put("/api/agents/codex/scope")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(narrowed.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {}", String::from_utf8_lossy(&body));
    let response: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(response["switchedModel"], "b/m3");
    assert_eq!(response["agent"]["model"], "b/m3");

    let (_, body) = call(&state, Request::get("/api/agents").body(Body::empty()).unwrap()).await;
    let agents: Value = serde_json::from_slice(&body).unwrap();
    let codex = agents
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["id"] == "codex")
        .unwrap();
    assert_eq!(codex["model"], "b/m3");

    // 范围未匹配任何模型时保留现有配置并给出提醒。
    let empty_match = json!({ "models": ["zzz/*"] });
    let (status, body) = call(
        &state,
        Request::put("/api/agents/codex/scope")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(empty_match.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let response: Value = serde_json::from_slice(&body).unwrap();
    assert!(response.get("switchedModel").is_none());
    assert!(response["warning"].as_str().unwrap().contains("未匹配到任何可用模型"));
    let (_, body) = call(&state, Request::get("/api/agents").body(Body::empty()).unwrap()).await;
    let agents: Value = serde_json::from_slice(&body).unwrap();
    let codex = agents
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["id"] == "codex")
        .unwrap();
    assert_eq!(codex["model"], "b/m3");

    // 清空范围恢复为全部模型可见。
    let cleared = json!({ "models": [] });
    let (status, body) = call(
        &state,
        Request::put("/api/agents/codex/scope")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(cleared.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let response: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(response["models"], json!([]));
    assert!(state.config_snapshot().await.agent_model_scopes.is_empty());

    // 未知 Agent 返回 404。
    let (status, _) = call(
        &state,
        Request::put("/api/agents/unknown/scope")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "models": [] }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
