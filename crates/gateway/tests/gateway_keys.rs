//! 网关命名密钥：管理 API、模型范围、有效期与用量归因。

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use agentx_config::{AppConfig, GatewayKeyConfig, ProviderConfig};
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

async fn spawn_ok_upstream(hits: Arc<AtomicUsize>) -> String {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| {
            let hits = hits.clone();
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                axum::Json(json!({
                    "id": "chatcmpl-1",
                    "object": "chat.completion",
                    "model": body["model"].as_str().unwrap_or("m"),
                    "choices": [{ "index": 0, "message": { "role": "assistant", "content": "hello" }, "finish_reason": "stop" }],
                    "usage": { "prompt_tokens": 12, "completion_tokens": 5, "total_tokens": 17 }
                }))
            }
        }),
    );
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

async fn send(
    state: &AppState,
    mut req: Request<Body>,
    bearer: Option<&str>,
) -> (StatusCode, Vec<u8>, axum::http::HeaderMap) {
    let token = match bearer {
        Some(token) => token.to_string(),
        None => state
            .config_snapshot()
            .await
            .gateway
            .api_key
            .unwrap_or_default(),
    };
    req.headers_mut().insert(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
    );
    let resp = agentx_gateway::router(state.clone())
        .oneshot(req)
        .await
        .unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    (status, bytes.to_vec(), headers)
}

fn json_body(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

fn chat_req(model: &str) -> Request<Body> {
    Request::post("/v1/chat/completions")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({ "model": model, "messages": [{ "role": "user", "content": "hi" }] }).to_string(),
        ))
        .unwrap()
}

#[tokio::test]
async fn gateway_key_crud_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        providers: vec![provider("a", "https://a.example/v1", &["m1", "m2"])],
        ..AppConfig::default()
    };
    let (state, _) = make_state(dir.path(), cfg).await;

    let (status, body, _) = send(
        &state,
        Request::post("/api/gateway-keys")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "name": "外部工具", "allowedModels": ["a/m1"], "ttlMs": 3_600_000 }).to_string(),
            ))
            .unwrap(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{}", String::from_utf8_lossy(&body));
    let created = json_body(&body);
    assert_eq!(created["name"], "外部工具");
    assert_eq!(created["enabled"], true);
    assert_eq!(created["allowedModels"], json!(["a/m1"]));
    assert_eq!(created["expired"], false);
    assert!(created["expiresAtMs"].as_i64().is_some());
    assert!(created["keyPreview"].as_str().unwrap().contains("..."));
    let id = created["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("gk-"));

    // 完整密钥通过单独接口读取，且响应禁止缓存。
    let (status, body, headers) = send(
        &state,
        Request::get(format!("/api/gateway-keys/{id}/key"))
            .body(Body::empty())
            .unwrap(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let secret = json_body(&body)["key"].as_str().unwrap().to_string();
    assert!(secret.starts_with("sk-"));
    assert_eq!(
        headers.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-store")
    );

    // 重名与非法范围被拒绝。
    let (status, _, _) = send(
        &state,
        Request::post("/api/gateway-keys")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "name": "外部工具" }).to_string()))
            .unwrap(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _, _) = send(
        &state,
        Request::post("/api/gateway-keys")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "name": "坏范围", "allowedModels": ["bad model"] }).to_string(),
            ))
            .unwrap(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 列表展示脱敏预览。
    let (status, body, _) = send(
        &state,
        Request::get("/api/gateway-keys").body(Body::empty()).unwrap(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list = json_body(&body);
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_ne!(list[0]["keyPreview"], json!(secret));

    // 更新：停用、改名、清空模型范围与有效期。
    let (status, body, _) = send(
        &state,
        Request::put(format!("/api/gateway-keys/{id}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "name": "外部工具（只读）",
                    "enabled": false,
                    "allowedModels": [],
                    "clearExpiry": true
                })
                .to_string(),
            ))
            .unwrap(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let updated = json_body(&body);
    assert_eq!(updated["name"], "外部工具（只读）");
    assert_eq!(updated["enabled"], false);
    assert_eq!(updated["allowedModels"], json!([]));
    assert_eq!(updated["expiresAtMs"], Value::Null);

    let (status, _, _) = send(
        &state,
        Request::delete(format!("/api/gateway-keys/{id}"))
            .body(Body::empty())
            .unwrap(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = send(
        &state,
        Request::delete(format!("/api/gateway-keys/{id}"))
            .body(Body::empty())
            .unwrap(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn named_key_enforces_model_scope_and_usage_attribution() {
    let hits = Arc::new(AtomicUsize::new(0));
    let base_url = spawn_ok_upstream(hits.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        providers: vec![provider("a", &base_url, &["m1", "m2"])],
        ..AppConfig::default()
    };
    let (state, usage_path) = make_state(dir.path(), cfg).await;

    let (status, body, _) = send(
        &state,
        Request::post("/api/gateway-keys")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "name": "外部工具", "allowedModels": ["a/m1"] }).to_string(),
            ))
            .unwrap(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let key_id = json_body(&body)["id"].as_str().unwrap().to_string();
    let (_, body, _) = send(
        &state,
        Request::get(format!("/api/gateway-keys/{key_id}/key"))
            .body(Body::empty())
            .unwrap(),
        None,
    )
    .await;
    let secret = json_body(&body)["key"].as_str().unwrap().to_string();

    // 范围外的模型被拒绝，且不会打到上游。
    let (status, body, _) = send(&state, chat_req("a/m2"), Some(&secret)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let message = String::from_utf8_lossy(&body);
    assert!(message.contains("该密钥无权使用模型"), "unexpected body: {message}");
    assert!(message.contains("a/m2"));
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // 范围内的模型可以正常使用。
    let (status, body, _) = send(&state, chat_req("a/m1"), Some(&secret)).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // 用量记录按密钥名称归因（中文名称经编码头还原）。
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    let log = tokio::fs::read_to_string(&usage_path).await.unwrap();
    let record: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    assert_eq!(record["agent"], "外部工具");
    assert_eq!(record["providerId"], "a");

    // /v1/models 只返回密钥范围内的模型；主密钥仍拿到完整列表。
    let (status, body, _) = send(
        &state,
        Request::get("/v1/models").body(Body::empty()).unwrap(),
        Some(&secret),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let scoped: Vec<String> = json_body(&body)["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(scoped, vec!["a/m1".to_string()]);

    let (_, body, _) = send(
        &state,
        Request::get("/v1/models").body(Body::empty()).unwrap(),
        None,
    )
    .await;
    let all: Vec<String> = json_body(&body)["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_string())
        .collect();
    assert!(all.contains(&"a/m2".to_string()));

    // 通配 `a/*` 放开 m2。
    let (status, _, _) = send(
        &state,
        Request::put(format!("/api/gateway-keys/{key_id}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "allowedModels": ["a/*"] }).to_string()))
            .unwrap(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = send(&state, chat_req("a/m2"), Some(&secret)).await;
    assert_eq!(status, StatusCode::OK);

    // 停用后拒绝，并提示已停用。
    let (status, _, _) = send(
        &state,
        Request::put(format!("/api/gateway-keys/{key_id}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "enabled": false }).to_string()))
            .unwrap(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body, _) = send(&state, chat_req("a/m1"), Some(&secret)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(String::from_utf8_lossy(&body).contains("已停用"));
}

#[tokio::test]
async fn expired_named_key_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = AppConfig {
        providers: vec![provider("a", "https://a.example/v1", &["m1"])],
        ..AppConfig::default()
    };
    cfg.gateway.api_key = Some("sk-base-key-12345678".into());
    cfg.gateway.keys.push(GatewayKeyConfig {
        id: "gk-expired".into(),
        name: "过期密钥".into(),
        key: "sk-expired-12345678".into(),
        enabled: true,
        allowed_models: vec![],
        expires_at_ms: Some(1_000),
        created_at_ms: 1,
    });
    let (state, _) = make_state(dir.path(), cfg).await;

    let (status, body, _) = send(&state, chat_req("a/m1"), Some("sk-expired-12345678")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(String::from_utf8_lossy(&body).contains("已过期"));

    // 主密钥不受影响。
    let (status, _, _) = send(&state, chat_req("a/m1"), Some("sk-base-key-12345678")).await;
    assert_ne!(status, StatusCode::UNAUTHORIZED);
}
