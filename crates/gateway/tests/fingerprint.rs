//! 模型指纹检测端到端测试：自调用网关、收集回答与历史记录。

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use agentx_config::{AppConfig, ProviderConfig};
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

/// 上游固定回答：根据挑战提示里的数字返回对应答案。
async fn spawn_mock_upstream(hits: Arc<AtomicUsize>) -> String {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request<Body>| {
            let hits = hits.clone();
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                let content = body["messages"][0]["content"].as_str().unwrap_or_default();
                let reply = if content.contains("847293") {
                    "521887581471"
                } else if content.contains("271") {
                    "86"
                } else {
                    "42"
                };
                let model = body["model"].as_str().unwrap_or("m").to_string();
                axum::Json(json!({
                    "id": "chatcmpl-fp",
                    "object": "chat.completion",
                    "model": model,
                    "choices": [{ "index": 0, "message": { "role": "assistant", "content": reply }, "finish_reason": "stop" }],
                    "usage": { "prompt_tokens": 10, "completion_tokens": 2, "total_tokens": 12 }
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

#[tokio::test]
async fn fingerprint_run_collects_answers_and_persists_history() {
    let hits = Arc::new(AtomicUsize::new(0));
    let base_url = spawn_mock_upstream(hits.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.json");
    let cfg = AppConfig {
        providers: vec![provider("a", &base_url, &["m1"])],
        ..AppConfig::default()
    };
    tokio::fs::write(&config_path, serde_json::to_vec_pretty(&cfg).unwrap())
        .await
        .unwrap();
    let state = AppState::load(config_path, dir.path().join("usage.jsonl"))
        .await
        .unwrap();
    // 启动真实监听，供检测任务通过网关回环调用。
    let addr = agentx_gateway::serve_until(state.clone(), "127.0.0.1", 0, std::future::pending())
        .await
        .unwrap();
    assert_ne!(addr.port(), 0);

    let (status, body) = call(
        &state,
        Request::get("/api/fingerprint/challenges").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap().as_array().unwrap().len(), 3);

    // 空模型列表被拒绝。
    let (status, _) = call(
        &state,
        Request::post("/api/fingerprint/runs")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "models": [] }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = call(
        &state,
        Request::post("/api/fingerprint/runs")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "models": ["a/m1"] }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{}", String::from_utf8_lossy(&body));
    let created: Value = serde_json::from_slice(&body).unwrap();
    let run_id = created["id"].as_str().unwrap().to_string();
    assert_eq!(created["status"], "running");
    assert_eq!(created["targets"][0]["model"], "a/m1");

    let mut completed = None;
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        let (status, body) = call(
            &state,
            Request::get(format!("/api/fingerprint/runs/{run_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let run: Value = serde_json::from_slice(&body).unwrap();
        if run["status"] == "completed" {
            completed = Some(run);
            break;
        }
    }
    let run = completed.expect("fingerprint run did not complete in time");
    assert_eq!(run["targets"][0]["status"], "done");
    let samples = run["targets"][0]["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 3);
    let by_id: HashMap<&str, &Value> = samples
        .iter()
        .map(|sample| (sample["challengeId"].as_str().unwrap(), sample))
        .collect();
    assert_eq!(by_id["random_pick"]["answer"], "42");
    assert_eq!(by_id["big_product"]["answer"], "521887581471");
    assert_eq!(by_id["collatz_steps"]["answer"], "86");
    assert_eq!(by_id["big_product"]["ok"], true);
    assert_eq!(by_id["big_product"]["status"], 200);
    assert_eq!(by_id["big_product"]["raw"], "521887581471");
    assert_eq!(hits.load(Ordering::SeqCst), 3);

    // 历史记录持久化并支持删除。
    let (status, body) = call(
        &state,
        Request::get("/api/fingerprint/history").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let history: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(history[0]["id"], run_id.as_str());
    assert!(dir.path().join("fingerprint-history.json").exists());

    let (status, _) = call(
        &state,
        Request::delete(format!("/api/fingerprint/history/{run_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(
        &state,
        Request::delete(format!("/api/fingerprint/history/{run_id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
