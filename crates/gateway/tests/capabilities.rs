//! Capability routing integration tests: vision fallback/cache, image and
//! video generation, speech, search and MCP endpoints.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use agentx_config::{
    AppConfig, AuthMode, CapabilitiesConfig, CapabilityTarget, ModelSettings, ProviderConfig,
    SearchApiConfig, SearchApiKind,
};
use agentx_core::Protocol;
use agentx_gateway::AppState;
use axum::body::Body;
use axum::extract::State;
use axum::http::{header, Method, Request, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tower::ServiceExt;

fn provider(id: &str, base_url: &str, models: Vec<&str>) -> ProviderConfig {
    ProviderConfig {
        id: id.to_string(),
        name: id.to_string(),
        protocol: Protocol::OpenAi,
        base_url: base_url.to_string(),
        base_urls: HashMap::new(),
        auth_mode: AuthMode::ApiKey,
        subscription_kind: None,
        api_keys: vec!["sk-test".into()],
        accounts: Vec::new(),
        models: models.into_iter().map(str::to_string).collect(),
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

async fn write_state(dir: &std::path::Path, mut cfg: AppConfig) -> AppState {
    cfg.gateway.api_key = Some("agentx-test-key-1234".into());
    let path = dir.join("config.json");
    tokio::fs::write(&path, serde_json::to_vec_pretty(&cfg).unwrap())
        .await
        .unwrap();
    AppState::load(path, dir.join("usage.jsonl")).await.unwrap()
}

async fn call_json(
    state: &AppState,
    method: Method,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, "Bearer agentx-test-key-1234")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = agentx_gateway::router(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 << 20)
        .await
        .unwrap();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

async fn spawn_mock(router: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn capabilities_api_exposes_effective_metadata_in_provider_order() {
    let temp = tempfile::tempdir().unwrap();
    let mut cfg = AppConfig::default();
    cfg.providers.push(provider(
        "p",
        "http://127.0.0.1:9/v1",
        vec![
            "deepseek-v4.1-flash",
            "gpt-6.2-sol",
            "gemini-3.1-flash-image-preview",
            "grok-imagine-video",
            "whisper-1",
        ],
    ));
    let state = write_state(temp.path(), cfg).await;
    let (status, body) = call_json(&state, Method::GET, "/api/capabilities", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let models = body["models"].as_array().unwrap();
    let by_model = |name: &str| {
        models
            .iter()
            .find(|item| item["model"] == name)
            .unwrap_or_else(|| panic!("missing model {name}"))
    };
    assert!(by_model("deepseek-v4.1-flash")["inputTypes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|value| value == "image"));
    assert!(by_model("gpt-6.2-sol")["inputTypes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|value| value == "image"));
    assert!(by_model("gemini-3.1-flash-image-preview")["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|value| value == "image_generation"));
    assert!(by_model("grok-imagine-video")["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|value| value == "video_generation"));
    assert!(by_model("whisper-1")["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|value| value == "speech_to_text"));
    assert!(by_model("deepseek-v4.1-flash")["accent"].is_string());
    let order: Vec<&str> = models
        .iter()
        .filter_map(|item| item["model"].as_str())
        .collect();
    assert_eq!(
        order,
        vec![
            "deepseek-v4.1-flash",
            "gpt-6.2-sol",
            "gemini-3.1-flash-image-preview",
            "grok-imagine-video",
            "whisper-1",
        ]
    );
}

#[tokio::test]
async fn capabilities_api_includes_unticked_catalog_media_models_for_custom_providers() {
    let temp = tempfile::tempdir().unwrap();
    let mut cfg = AppConfig::default();
    let mut custom = provider("custom", "http://127.0.0.1:9/v1", vec!["gpt-6.2-sol"]);
    custom.available_models = vec![
        "gpt-6.2-sol".into(),
        "gpt-image-1".into(),
        "deepseek-v4.1-flash".into(),
    ];
    cfg.providers.push(custom);

    let mut subscription = provider("sub", "http://127.0.0.1:9/v1", vec!["hy-image-3.5"]);
    subscription.auth_mode = AuthMode::Subscription;
    subscription.subscription_kind = Some(Default::default());
    subscription.available_models = vec!["hy-image-3.5".into(), "gpt-image-1".into()];
    cfg.providers.push(subscription);

    let state = write_state(temp.path(), cfg).await;
    let (status, body) = call_json(&state, Method::GET, "/api/capabilities", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let models = body["models"].as_array().unwrap();
    let find = |value: &str| models.iter().find(|item| item["value"] == value);

    let unticked = find("custom/gpt-image-1")
        .unwrap_or_else(|| panic!("missing unticked image model: {models:?}"));
    assert_eq!(unticked["providerId"], "custom");
    assert!(unticked["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|value| value == "image_generation"));
    assert!(unticked["inputTypes"].as_array().unwrap().is_empty());

    // Unticked catalog models without media capabilities stay out of capability options.
    assert!(find("custom/deepseek-v4.1-flash").is_none());

    // Subscription providers never expose or fall back to media capabilities.
    let sub_model = find("sub/hy-image-3.5").unwrap();
    assert!(!sub_model["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|value| value == "image_generation"));
    assert!(find("sub/gpt-image-1").is_none());
}

#[tokio::test]
async fn capabilities_api_keeps_workbuddy_plugin_media_models() {
    let temp = tempfile::tempdir().unwrap();
    let mut cfg = AppConfig::default();
    let mut wb = provider(
        "plugin-workbuddy-ai-chat",
        "http://127.0.0.1:9/__plugin_bridge/token/workbuddy-ai/chat/v1",
        vec![
            "workbuddy-ai/kling-video-v3",
            "workbuddy-ai/workbuddy-tts",
            "workbuddy-ai/workbuddy-transcribe",
        ],
    );
    wb.model_map.insert(
        "workbuddy-ai/kling-video-v3".into(),
        "kling-video-v3".into(),
    );
    wb.model_settings.insert(
        "workbuddy-ai/kling-video-v3".into(),
        ModelSettings {
            capabilities: vec!["video_generation".into()],
            ..Default::default()
        },
    );
    wb.model_settings.insert(
        "workbuddy-ai/workbuddy-tts".into(),
        ModelSettings {
            capabilities: vec!["text_to_speech".into()],
            ..Default::default()
        },
    );
    wb.model_settings.insert(
        "workbuddy-ai/workbuddy-transcribe".into(),
        ModelSettings {
            capabilities: vec!["speech_to_text".into()],
            ..Default::default()
        },
    );
    cfg.providers.push(wb);
    let state = write_state(temp.path(), cfg).await;
    let (status, body) = call_json(&state, Method::GET, "/api/capabilities", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let models = body["models"].as_array().unwrap();
    let caps = |value: &str| -> Vec<String> {
        models
            .iter()
            .find(|item| item["value"] == value)
            .unwrap_or_else(|| panic!("missing model {value}: {models:?}"))["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect()
    };
    assert!(caps("workbuddy-ai/kling-video-v3").contains(&"video_generation".into()));
    assert!(caps("workbuddy-ai/workbuddy-tts").contains(&"text_to_speech".into()));
    assert!(caps("workbuddy-ai/workbuddy-transcribe").contains(&"speech_to_text".into()));
}

#[tokio::test]
async fn capabilities_api_keeps_muse_plugin_media_models() {
    let temp = tempfile::tempdir().unwrap();
    let mut cfg = AppConfig::default();
    let mut muse = provider(
        "plugin-muse-chat",
        "http://127.0.0.1:9/__plugin_bridge/token/muse/chat/v1",
        vec!["muse/muse-spark"],
    );
    muse.available_models = vec!["muse/muse-image".into(), "muse/muse-video".into()];
    muse.model_map
        .insert("muse/muse-image".into(), "muse-image".into());
    muse.model_map
        .insert("muse/muse-video".into(), "muse-video".into());
    muse.model_settings.insert(
        "muse/muse-image".into(),
        ModelSettings {
            capabilities: vec!["image_generation".into()],
            ..Default::default()
        },
    );
    muse.model_settings.insert(
        "muse/muse-video".into(),
        ModelSettings {
            capabilities: vec!["video_generation".into()],
            ..Default::default()
        },
    );
    cfg.providers.push(muse);
    let state = write_state(temp.path(), cfg).await;
    let (status, body) = call_json(&state, Method::GET, "/api/capabilities", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let models = body["models"].as_array().unwrap();
    let caps = |value: &str| -> Vec<String> {
        models
            .iter()
            .find(|item| item["value"] == value)
            .unwrap_or_else(|| panic!("missing model {value}: {models:?}"))["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect()
    };
    assert!(caps("muse/muse-image").contains(&"image_generation".into()));
    assert!(caps("muse/muse-video").contains(&"video_generation".into()));
    assert!(models
        .iter()
        .any(|item| item["value"] == "muse/muse-spark"));
}

#[tokio::test]
async fn capabilities_api_masks_and_preserves_search_keys() {
    let temp = tempfile::tempdir().unwrap();
    let mut cfg = AppConfig::default();
    cfg.providers
        .push(provider("p", "http://127.0.0.1:9/v1", vec!["m"]));
    let state = write_state(temp.path(), cfg).await;

    let (status, body) = call_json(
        &state,
        Method::PUT,
        "/api/capabilities",
        json!({
            "vision": "auto",
            "image": {"model": "p/m"},
            "video": "off",
            "speechToText": "auto",
            "textToSpeech": "off",
            "imageResolution": "1024x1024",
            "imageTimeoutSecs": 600,
            "search": {
                "prefer": "providerFirst",
                "provider": "auto",
                "nativeModels": "native",
                "resultCount": 6,
                "webContentLimit": 2048,
                "apis": [{
                    "id": "",
                    "kind": "tavily",
                    "name": "Tavily",
                    "baseUrl": "",
                    "enabled": true,
                    "apiKeys": ["tvly-super-secret-1234", "tvly-second-5678"]
                }]
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let api = &body["config"]["search"]["apis"][0];
    assert_eq!(api["apiKeyCount"], 2);
    let preview = api["apiKeyPreviews"][0].as_str().unwrap();
    assert!(preview.contains("••••"));
    assert!(!preview.contains("super-secret"));
    let api_id = api["id"].as_str().unwrap().to_string();
    let saved = state.config_snapshot().await;
    assert_eq!(saved.capabilities.search.apis[0].api_keys.len(), 2);
    assert_eq!(
        saved.capabilities.image,
        CapabilityTarget::Model("p/m".into())
    );

    // Updating without apiKeys preserves existing keys for the same API id.
    let (status, body) = call_json(
        &state,
        Method::PUT,
        "/api/capabilities",
        json!({
            "vision": "auto",
            "image": "auto",
            "video": "off",
            "speechToText": "auto",
            "textToSpeech": "off",
            "imageResolution": "auto",
            "imageTimeoutSecs": 900,
            "search": {
                "prefer": "apiFirst",
                "provider": "off",
                "nativeModels": "proxy",
                "resultCount": 10,
                "webContentLimit": 4096,
                "apis": [{
                    "id": api_id,
                    "kind": "tavily",
                    "name": "Tavily",
                    "baseUrl": "",
                    "enabled": true
                }]
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["config"]["search"]["apis"][0]["apiKeyCount"], 2);
    assert_eq!(body["config"]["search"]["resultCount"], 10);
    let saved = state.config_snapshot().await;
    assert_eq!(saved.capabilities.search.apis[0].api_keys.len(), 2);
}

#[derive(Clone, Default)]
struct MediaMock {
    requests: Arc<Mutex<Vec<String>>>,
}

async fn mock_image(State(mock): State<MediaMock>, Json(body): Json<Value>) -> Json<Value> {
    mock.requests.lock().await.push(body.to_string());
    let png = base64::engine::general_purpose::STANDARD.encode(b"fake-png-bytes");
    Json(json!({
        "created": 1,
        "data": [{ "b64_json": png }]
    }))
}

async fn mock_create_video(State(mock): State<MediaMock>, Json(body): Json<Value>) -> Json<Value> {
    mock.requests.lock().await.push(body.to_string());
    Json(json!({ "id": "up-video-1", "status": "queued" }))
}

async fn mock_get_video(State(_mock): State<MediaMock>) -> Json<Value> {
    Json(json!({ "id": "up-video-1", "status": "completed", "progress": 100 }))
}

async fn mock_video_content() -> Vec<u8> {
    b"fake-mp4-bytes".to_vec()
}

async fn mock_speech() -> Vec<u8> {
    b"fake-mp3-bytes".to_vec()
}

async fn mock_transcriptions() -> Json<Value> {
    Json(json!({ "text": "你好世界" }))
}

#[tokio::test]
async fn image_generation_uses_unticked_catalog_model() {
    let temp = tempfile::tempdir().unwrap();
    let mock = MediaMock::default();
    let router = Router::new()
        .route("/v1/images/generations", post(mock_image))
        .with_state(mock.clone());
    let base = spawn_mock(router).await;

    let mut cfg = AppConfig::default();
    let mut p = provider("p", &format!("{base}/v1"), vec!["text-model"]);
    p.available_models = vec!["text-model".into(), "gpt-image-1".into()];
    cfg.providers.push(p);
    cfg.capabilities = CapabilitiesConfig {
        image: CapabilityTarget::Model("p/gpt-image-1".into()),
        image_resolution: "auto".into(),
        image_timeout_secs: 30,
        ..Default::default()
    };
    let state = write_state(temp.path(), cfg).await;

    let (status, body) = call_json(
        &state,
        Method::POST,
        "/v1/images/generations",
        json!({ "prompt": "一只橘猫" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let requests = mock.requests.lock().await;
    let sent: Value = serde_json::from_str(&requests[0]).unwrap();
    assert_eq!(sent["model"], "gpt-image-1");
}

#[tokio::test]
async fn image_video_speech_and_mcp_work_with_openai_mock() {
    let temp = tempfile::tempdir().unwrap();
    let mock = MediaMock::default();
    let router = Router::new()
        .route("/v1/images/generations", post(mock_image))
        .route("/v1/videos", post(mock_create_video))
        .route("/v1/videos/{id}", get(mock_get_video))
        .route("/v1/videos/{id}/content", get(mock_video_content))
        .route("/v1/audio/transcriptions", post(mock_transcriptions))
        .route("/v1/audio/speech", post(mock_speech))
        .with_state(mock.clone());
    let base = spawn_mock(router).await;

    let mut cfg = AppConfig::default();
    let mut p = provider(
        "p",
        &format!("{base}/v1"),
        vec!["img-model", "video-model", "stt-model", "tts-model"],
    );
    for (model, capability) in [
        ("img-model", "image_generation"),
        ("video-model", "video_generation"),
        ("stt-model", "speech_to_text"),
        ("tts-model", "text_to_speech"),
    ] {
        p.model_settings.insert(
            model.to_string(),
            ModelSettings {
                capabilities: vec![capability.to_string()],
                ..Default::default()
            },
        );
    }
    cfg.providers.push(p);
    cfg.capabilities = CapabilitiesConfig {
        image: CapabilityTarget::Model("p/img-model".into()),
        video: CapabilityTarget::Model("p/video-model".into()),
        speech_to_text: CapabilityTarget::Model("p/stt-model".into()),
        text_to_speech: CapabilityTarget::Model("p/tts-model".into()),
        image_resolution: "512x512".into(),
        image_timeout_secs: 30,
        ..Default::default()
    };
    let state = write_state(temp.path(), cfg).await;

    let (status, body) = call_json(
        &state,
        Method::POST,
        "/v1/images/generations",
        json!({ "prompt": "一只橘猫" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["data"][0]["b64_json"].as_str().is_some());
    {
        let requests = mock.requests.lock().await;
        let sent: Value = serde_json::from_str(&requests[0]).unwrap();
        assert_eq!(sent["model"], "img-model");
        assert_eq!(sent["size"], "512x512");
        assert_eq!(sent["prompt"], "一只橘猫");
    }

    // MCP image server: initialize, tools/list, generate_image.
    let (status, init) = call_json(
        &state,
        Method::POST,
        "/mcp/agentx/image",
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2024-11-05" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
    let (_, listed) = call_json(
        &state,
        Method::POST,
        "/mcp/agentx/image",
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    )
    .await;
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(names.contains(&"generate_image"));
    assert!(names.contains(&"generate_video"));
    let (_, called) = call_json(
        &state,
        Method::POST,
        "/mcp/agentx/image",
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "generate_image", "arguments": { "prompt": "画一只猫" } }
        }),
    )
    .await;
    let content = called["result"]["content"].as_array().unwrap();
    assert!(content.iter().any(|item| item["type"] == "image"));
    let text = content
        .iter()
        .find(|item| item["type"] == "text")
        .and_then(|item| item["text"].as_str())
        .unwrap();
    assert!(text.contains("/v1/media/images/"));

    // Video: create -> poll -> content.
    let (status, created) = call_json(
        &state,
        Method::POST,
        "/v1/videos",
        json!({ "prompt": "海边日落" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let job_id = created["id"].as_str().unwrap().to_string();
    assert_eq!(created["status"], "queued");
    let request = Request::builder()
        .method(Method::GET)
        .uri(format!("/v1/videos/{job_id}"))
        .header(header::AUTHORIZATION, "Bearer agentx-test-key-1234")
        .body(Body::empty())
        .unwrap();
    let response = agentx_gateway::router(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let polled: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(polled["status"], "completed");
    let request = Request::builder()
        .method(Method::GET)
        .uri(format!("/v1/videos/{job_id}/content"))
        .header(header::AUTHORIZATION, "Bearer agentx-test-key-1234")
        .body(Body::empty())
        .unwrap();
    let response = agentx_gateway::router(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    assert_eq!(&bytes[..], b"fake-mp4-bytes");

    // MCP generation_result on a fresh completed job.
    let (_, created2) = call_json(
        &state,
        Method::POST,
        "/mcp/agentx/image",
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "generate_video", "arguments": { "prompt": "森林" } }
        }),
    )
    .await;
    let created_text = created2["result"]["content"][0]["text"].as_str().unwrap();
    let mcp_job = created_text
        .lines()
        .find_map(|line| line.strip_prefix("任务 ID："))
        .unwrap()
        .trim()
        .to_string();
    let (_, result) = call_json(
        &state,
        Method::POST,
        "/mcp/agentx/image",
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "generation_result", "arguments": { "jobId": mcp_job } }
        }),
    )
    .await;
    let result_text = result["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(result_text.contains("视频生成完成"), "{result}");

    // Speech text-to-speech (JSON) and speech-to-text (multipart).
    let (status, _) = call_json(
        &state,
        Method::POST,
        "/v1/audio/speech",
        json!({ "input": "你好" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let boundary = "XBOUNDARY123";
    let multipart = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nstt-model\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFFxxxx\r\n--{boundary}--\r\n"
    );
    let request = Request::builder()
        .method(Method::POST)
        .uri("/v1/audio/transcriptions")
        .header(header::AUTHORIZATION, "Bearer agentx-test-key-1234")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(multipart))
        .unwrap();
    let response = agentx_gateway::router(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body["text"], "你好世界");
}

#[derive(Clone, Default)]
struct VisionMock {
    calls: Arc<Mutex<Vec<Value>>>,
}

async fn mock_chat(State(mock): State<VisionMock>, Json(body): Json<Value>) -> Json<Value> {
    mock.calls.lock().await.push(body.clone());
    let model = body["model"].as_str().unwrap_or_default();
    let content = if model.contains("vision-model") {
        "这是一张测试图片，画面中有红色方块。"
    } else {
        "收到图片描述"
    };
    Json(json!({
        "id": "chatcmpl-test",
        "object": "chat.completion",
        "created": 0,
        "model": model,
        "choices": [{
            "index": 0,
            "message": { "role": "assistant", "content": content },
            "finish_reason": "stop"
        }],
        "usage": { "prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5 }
    }))
}

#[tokio::test]
async fn vision_fallback_replaces_images_and_caches() {
    let temp = tempfile::tempdir().unwrap();
    let mock = VisionMock::default();
    let router = Router::new()
        .route("/v1/chat/completions", post(mock_chat))
        .with_state(mock.clone());
    let base = spawn_mock(router).await;

    let mut cfg = AppConfig::default();
    let mut p = provider(
        "p",
        &format!("{base}/v1"),
        vec!["text-model", "vision-model"],
    );
    p.model_settings.insert(
        "text-model".into(),
        ModelSettings {
            input_types: vec!["text".into()],
            ..Default::default()
        },
    );
    p.model_settings.insert(
        "vision-model".into(),
        ModelSettings {
            input_types: vec!["text".into(), "image".into()],
            ..Default::default()
        },
    );
    cfg.providers.push(p);
    cfg.capabilities.vision = CapabilityTarget::Model("p/vision-model".into());
    let state = write_state(temp.path(), cfg).await;

    let addr = agentx_gateway::serve_until(state.clone(), "127.0.0.1", 0, async {
        std::future::pending::<()>().await;
    })
    .await
    .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let body = json!({
        "model": "text-model",
        "stream": false,
        "messages": [{
            "role": "user",
            "content": [
                { "type": "text", "text": "看看这张图" },
                { "type": "image_url", "image_url": { "url": "data:image/png;base64,AAAA" } }
            ]
        }]
    });
    let response = client
        .post(format!("http://{addr}/v1/chat/completions"))
        .bearer_auth("agentx-test-key-1234")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let value: Value = response.json().await.unwrap();
    assert_eq!(value["choices"][0]["message"]["content"], "收到图片描述");
    {
        let calls = mock.calls.lock().await;
        assert_eq!(calls.len(), 2, "one vision call + one text call");
        let vision_call = calls
            .iter()
            .find(|body| body["model"] == "p/vision-model" || body["model"] == "vision-model");
        assert!(vision_call.is_some(), "vision upstream call: {calls:?}");
        let text_call = calls
            .iter()
            .find(|body| body["model"] == "text-model")
            .unwrap();
        let serialized = text_call.to_string();
        assert!(serialized.contains("这是一张测试图片"));
    }
    // Same image again hits the description cache.
    let response = client
        .post(format!("http://{addr}/v1/chat/completions"))
        .bearer_auth("agentx-test-key-1234")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let calls = mock.calls.lock().await;
    let vision_calls = calls
        .iter()
        .filter(|body| {
            body["model"]
                .as_str()
                .is_some_and(|m| m.contains("vision-model"))
        })
        .count();
    assert_eq!(vision_calls, 1, "second request should use cache");
}

#[derive(Clone, Default)]
struct SearchMock {
    queries: Arc<Mutex<Vec<String>>>,
}

async fn mock_tavily(State(mock): State<SearchMock>, Json(body): Json<Value>) -> Json<Value> {
    mock.queries
        .lock()
        .await
        .push(body["query"].as_str().unwrap_or_default().to_string());
    Json(json!({
        "results": [{
            "title": "AgentX 文档",
            "url": "https://example.com/agentx",
            "content": "AgentX 是一个本地 AI 网关。"
        }]
    }))
}

#[tokio::test]
async fn search_api_and_web_search_mcp_work() {
    let temp = tempfile::tempdir().unwrap();
    let mock = SearchMock::default();
    let router = Router::new()
        .route("/search", post(mock_tavily))
        .with_state(mock.clone());
    let base = spawn_mock(router).await;
    let mut cfg = AppConfig::default();
    cfg.capabilities.search.apis.push(SearchApiConfig {
        id: "tavily".into(),
        kind: SearchApiKind::Tavily,
        name: "Tavily".into(),
        api_keys: vec!["tvly-test-key".into()],
        base_url: base,
        enabled: true,
    });
    let state = write_state(temp.path(), cfg).await;

    let (status, body) = call_json(
        &state,
        Method::POST,
        "/v1/search",
        json!({ "query": "AgentX", "count": 3 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["source"], "api");
    assert_eq!(body["results"][0]["title"], "AgentX 文档");
    assert_eq!(mock.queries.lock().await[0], "AgentX");

    let (_, mcp) = call_json(
        &state,
        Method::POST,
        "/mcp/agentx/web-search",
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "web_search", "arguments": { "query": "Rust" } }
        }),
    )
    .await;
    let text = mcp["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(text.contains("AgentX 文档"), "{mcp}");

    let (_, fetched) = call_json(
        &state,
        Method::POST,
        "/mcp/agentx/web-search",
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "web_fetch", "arguments": { "url": "http://127.0.0.1:3426/secret" } }
        }),
    )
    .await;
    assert_eq!(fetched["result"]["isError"], true);
    let message = fetched["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(message.contains("不允许访问"), "{fetched}");
    tokio::time::sleep(Duration::from_millis(20)).await;
}
