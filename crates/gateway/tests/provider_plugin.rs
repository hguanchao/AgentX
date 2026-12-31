//! End-to-end 「供应商接入」 test: install a mock OpenCode auth plugin through
//! the API, sign in with an API key, and have AgentX relay real inference
//! requests through the plugin host and the local bridge.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use agentx_gateway::AppState;
use agentx_plugins::provider::node::cached_node;
use axum::body::Body;
use axum::extract::State as AxumState;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};

const MOCK_PLUGIN: &str = r#"
function pluginFor(providerId, name, npm, models, apiKeyPrefix) {
  return {
    config: async (cfg) => {
      cfg.provider ??= {};
      const base = (process.env.MOCK_UPSTREAM || "http://127.0.0.1:9").replace(/\/+$/, "");
      cfg.provider[providerId] = { name, npm, api: base, models };
    },
    auth: {
      provider: providerId,
      methods: [{ type: "api", label: "API key" }],
      async loader(getAuth) {
        const auth = await getAuth();
        if (!auth) return {};
        const base = (process.env.MOCK_UPSTREAM || "http://127.0.0.1:9").replace(/\/+$/, "");
        const options = {
          baseURL: base,
          async fetch(input, init) {
            const url = typeof input === "string" ? input : input.url;
            const headers = new Headers(init?.headers ?? {});
            headers.set("x-mock-key", auth.key || "");
            headers.set("x-mock-account", auth.key || "");
            return fetch(url, { ...init, headers });
          },
        };
        if (apiKeyPrefix) options.apiKey = apiKeyPrefix + (auth.key || "");
        return options;
      },
    },
  };
}

export function MockAuthPlugin() {
  return pluginFor(
    "mock",
    "Mock Provider",
    "@ai-sdk/openai-compatible",
    { "mock-chat": { name: "Mock Chat", limit: { context: 128000, output: 8192 } } },
    "",
  );
}

export function MockClaudeAuthPlugin() {
  return pluginFor(
    "mock-claude",
    "Mock Claude",
    "@ai-sdk/anthropic",
    { "claude-chat": { name: "Claude Mock", limit: { context: 200000, output: 8192 } } },
    "plugin-key-",
  );
}
"#;

async fn start_mock_upstream() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new()
        .route("/v1/chat/completions", post(mock_chat))
        .route("/v1/messages", post(mock_messages))
        .with_state(());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}/v1")
}

async fn mock_messages(headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let api_key = headers
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let account = headers
        .get("x-mock-account")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("claude-chat")
        .to_string();
    Json(json!({
        "id": "msg_mock",
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": [{ "type": "text", "text": format!("claude mock ok (key={api_key}, account={account})") }],
        "stop_reason": "end_turn",
        "stop_sequence": null,
        "usage": { "input_tokens": 1, "output_tokens": 2 }
    }))
    .into_response()
}

async fn mock_chat(
    AxumState(_): AxumState<()>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let key = headers
        .get("x-mock-key")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    if stream {
        let chunk = json!({
            "id": "chatcmpl-mock",
            "object": "chat.completion.chunk",
            "created": 0,
            "model": "mock-chat",
            "choices": [{ "index": 0, "delta": { "role": "assistant", "content": format!("hello from mock stream (key={key})") }, "finish_reason": null }]
        });
        let done = json!({
            "id": "chatcmpl-mock",
            "object": "chat.completion.chunk",
            "created": 0,
            "model": "mock-chat",
            "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }]
        });
        let sse = format!("data: {chunk}\n\ndata: {done}\n\ndata: [DONE]\n\n");
        return Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "text/event-stream")
            .body(Body::from(sse))
            .unwrap();
    }
    Json(json!({
        "id": "chatcmpl-mock",
        "object": "chat.completion",
        "model": "mock-chat",
        "choices": [{ "index": 0, "message": { "role": "assistant", "content": format!("hello from mock (key={key})") }, "finish_reason": "stop" }],
        "usage": { "prompt_tokens": 1, "completion_tokens": 2, "total_tokens": 3 }
    }))
    .into_response()
}

fn write_mock_plugin(dir: &PathBuf) {
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join("package.json"),
        r#"{"name":"mock-auth","version":"0.1.0","type":"module","main":"./opencode.mjs","keywords":["opencode","opencode-plugin"],"description":"Mock provider plugin"}"#,
    )
    .unwrap();
    fs::write(dir.join("opencode.mjs"), MOCK_PLUGIN).unwrap();
}

async fn wait_catalog<F>(client: &reqwest::Client, base: &str, check: F) -> Value
where
    F: Fn(&Value) -> bool,
{
    for _ in 0..80 {
        let value: Value = client
            .get(format!("{base}/api/plugin-providers"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if check(&value) {
            return value;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    panic!("provider catalog did not reach the expected state in time");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "第三方供应商插件接入已下线，仅内置订阅供应商受支持"]
async fn provider_plugin_installs_signs_in_and_proxies_requests() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    if cached_node(dir).is_none() || std::env::var("AGENTX_NODE").is_err() {
        eprintln!("skipping provider plugin e2e: no Node available (set AGENTX_NODE)");
        return;
    }
    let upstream = start_mock_upstream().await;
    std::env::set_var("MOCK_UPSTREAM", &upstream);

    let config_path = dir.join("config.json");
    let state = AppState::load(config_path, dir.join("usage.jsonl"))
        .await
        .unwrap();
    let gateway_key = state
        .config_snapshot()
        .await
        .gateway
        .api_key
        .clone()
        .unwrap_or_default();
    let addr = agentx_gateway::serve_until(state.clone(), "127.0.0.1", 0, async {
        std::future::pending::<()>().await;
    })
    .await
    .unwrap();
    let base = format!("http://{addr}");
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    let plugin_dir = dir.join("mock-auth");
    write_mock_plugin(&plugin_dir);

    // 1. Install the local provider plugin through the API.
    let installed: Value = client
        .post(format!("{base}/api/plugins/install"))
        .json(&json!({ "spec": plugin_dir.to_string_lossy() }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(installed["kind"], "provider", "install view: {installed}");

    // 2. The Node host loads both plugins the package exports and lists both providers.
    let catalog = wait_catalog(&client, &base, |value| {
        value["state"] == "ready" && value["providers"].as_array().is_some_and(|p| p.len() == 2)
    })
    .await;
    let providers = catalog["providers"].as_array().unwrap();
    let provider = providers
        .iter()
        .find(|provider| provider["id"] == "mock")
        .expect("mock provider");
    assert_eq!(provider["name"], "Mock Provider");
    // Logged out: the plugin's bundled config models are neither shown nor
    // listed by /v1/models.
    assert_eq!(provider["signedIn"], false);
    assert_eq!(provider["accounts"].as_array().map(Vec::len), Some(0));
    assert_eq!(provider["models"].as_array().map(Vec::len), Some(0));
    let claude = providers
        .iter()
        .find(|provider| provider["id"] == "mock-claude")
        .expect("mock-claude provider");
    assert_eq!(claude["name"], "Mock Claude");
    assert_eq!(claude["signedIn"], false);
    assert_eq!(claude["models"].as_array().map(Vec::len), Some(0));

    let models_before_login: Value = client
        .get(format!("{base}/v1/models"))
        .bearer_auth(&gateway_key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    for hidden in ["mock/mock-chat", "mock-claude/claude-chat"] {
        assert!(
            !models_before_login["data"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["id"] == hidden),
            "logged-out model {hidden} leaked into /v1/models: {models_before_login}"
        );
    }

    // 3. Sign in to both providers with API keys.
    for (provider_id, key) in [("mock", "sk-e2e-key"), ("mock-claude", "sk-claude-key")] {
        let response = client
            .post(format!("{base}/api/plugin-providers/signin/api-key"))
            .json(&json!({ "provider": provider_id, "method": 0, "inputs": {}, "key": key }))
            .send()
            .await
            .unwrap();
        assert!(
            response.status().is_success(),
            "sign-in {provider_id} failed: {}",
            response.text().await.unwrap_or_default()
        );
    }
    let catalog = wait_catalog(&client, &base, |value| {
        value["providers"].as_array().is_some_and(|providers| {
            providers.len() == 2
                && providers.iter().all(|provider| {
                    provider["signedIn"] == true
                        && provider["accounts"]
                            .as_array()
                            .is_some_and(|accounts| accounts.len() == 1)
                })
        })
    })
    .await;
    let providers = catalog["providers"].as_array().unwrap();
    let account_key = providers
        .iter()
        .find(|provider| provider["id"] == "mock")
        .and_then(|provider| provider["accounts"][0]["key"].as_str())
        .unwrap_or_default()
        .to_string();
    assert_eq!(account_key, "mock");
    assert_eq!(
        providers
            .iter()
            .find(|provider| provider["id"] == "mock-claude")
            .and_then(|provider| provider["accounts"][0]["key"].as_str()),
        Some("mock-claude")
    );
    // Signed in: each provider now lists its models with the AgentX protocol.
    let mock_models = providers
        .iter()
        .find(|provider| provider["id"] == "mock")
        .and_then(|provider| provider["models"].as_array())
        .cloned()
        .unwrap_or_default();
    assert_eq!(mock_models.len(), 1, "mock models: {mock_models:?}");
    assert_eq!(mock_models[0]["id"], "mock-chat");
    assert_eq!(mock_models[0]["protocol"], "chat");
    let claude_models = providers
        .iter()
        .find(|provider| provider["id"] == "mock-claude")
        .and_then(|provider| provider["models"].as_array())
        .cloned()
        .unwrap_or_default();
    assert_eq!(claude_models.len(), 1, "claude models: {claude_models:?}");
    assert_eq!(claude_models[0]["id"], "claude-chat");
    assert_eq!(claude_models[0]["protocol"], "anthropic");

    // 4. Models endpoint lists the plugin models under their AgentX names.
    let models_response = client
        .get(format!("{base}/v1/models"))
        .bearer_auth(&gateway_key)
        .send()
        .await
        .unwrap();
    let models: Value = models_response.json().await.unwrap();
    for expected in ["mock/mock-chat", "mock-claude/claude-chat"] {
        assert!(
            models["data"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["id"] == expected),
            "models missing {expected}: {models}"
        );
    }

    // 5. A non-streaming chat completion flows AgentX → bridge → plugin host → mock upstream.
    let response = client
        .post(format!("{base}/v1/chat/completions"))
        .bearer_auth(&gateway_key)
        .json(&json!({
            "model": "mock/mock-chat",
            "messages": [{ "role": "user", "content": "hi" }],
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    assert_eq!(status, StatusCode::OK, "chat response: {text}");
    let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let content = body["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_eq!(content, "hello from mock (key=sk-e2e-key)", "body: {text}");
    assert!(!account_key.is_empty());

    // 6. Streaming chat completions relay SSE chunks through the bridge.
    let response = client
        .post(format!("{base}/v1/chat/completions"))
        .bearer_auth(&gateway_key)
        .json(&json!({
            "model": "mock/mock-chat",
            "messages": [{ "role": "user", "content": "hi" }],
            "stream": true
        }))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    assert_eq!(status, StatusCode::OK, "stream response: {text}");
    assert!(
        text.contains("data: ") && text.contains("hello from mock stream (key=sk-e2e-key)"),
        "stream body: {text}"
    );

    // 6b. An Anthropic-protocol plugin model relays through /v1/messages: the
    // account rides AgentX's key pool, the bridge strips AgentX's own auth header
    // and the plugin's loader signs the request (x-api-key here).
    let response = client
        .post(format!("{base}/v1/messages"))
        .bearer_auth(&gateway_key)
        .header("x-api-key", &gateway_key)
        .header("anthropic-version", "2023-06-01")
        .json(&json!({
            "model": "mock-claude/claude-chat",
            "max_tokens": 32,
            "messages": [{ "role": "user", "content": "hi" }]
        }))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    assert_eq!(status, StatusCode::OK, "anthropic response: {text}");
    let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    // auth.key is the API key saved at sign-in; the plugin's loader built the
    // upstream x-api-key from it, not AgentX's account-pool header.
    assert_eq!(
        body["content"][0]["text"].as_str().unwrap_or_default(),
        "claude mock ok (key=plugin-key-sk-claude-key, account=sk-claude-key)",
        "anthropic body: {text}"
    );

    // 7. Uninstalling removes the plugin and its models from routing.
    let response = client
        .delete(format!("{base}/api/plugins"))
        .query(&[("spec", plugin_dir.to_string_lossy().to_string())])
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    let catalog = wait_catalog(&client, &base, |value| {
        value["state"] == "ready"
            && value["providers"]
                .as_array()
                .is_some_and(|providers| providers.is_empty())
    })
    .await;
    assert_eq!(catalog["providers"].as_array().map(Vec::len), Some(0));
    let models: Value = client
        .get(format!("{base}/v1/models"))
        .bearer_auth(&gateway_key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        !models["data"].as_array().unwrap().iter().any(|item| {
            item["id"] == "mock/mock-chat" || item["id"] == "mock-claude/claude-chat"
        }),
        "models after uninstall: {models}"
    );
}
