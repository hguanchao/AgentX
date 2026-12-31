//! Provider-plugin host smoke test with a mock OpenCode auth plugin.
//!
//! Needs a Node binary: set `AGENTX_NODE` (or let AgentX download its pinned Node
//! first); the test is skipped when none is cached so `cargo test` stays
//! offline-friendly.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use agentx_plugins::provider::node::cached_node;
use agentx_plugins::provider::{HostMessage, ProviderManager};
use agentx_plugins::store::{PluginEntry, PluginStore, SourceKind};
use base64::Engine as _;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const MOCK_PLUGIN: &str = r#"
export function MockAuthPlugin() {
  return {
    config: async (cfg) => {
      cfg.provider ??= {};
      const base = (process.env.MOCK_UPSTREAM || "http://127.0.0.1:9").replace(/\/+$/, "");
      cfg.provider.mock = {
        name: "Mock Provider",
        npm: "@ai-sdk/openai-compatible",
        api: base,
        models: {
          "mock-chat": { name: "Mock Chat", limit: { context: 128000, output: 8192 } },
        },
      };
    },
    auth: {
      provider: "mock",
      methods: [
        { type: "api", label: "API key" },
        {
          type: "oauth",
          label: "OAuth code",
          authorize: async () => ({
            url: "https://example.test/authorize?flow=code",
            instructions: "Paste the code shown after approving.",
            method: "code",
            callback: async (code) => {
              if (String(code).trim() !== "good-code") return { type: "failed", error: "invalid code" };
              return { type: "success", access: "acc-code", refresh: "ref-code", expires: Date.now() + 3600000 };
            },
          }),
        },
        {
          type: "oauth",
          label: "OAuth auto",
          authorize: async () => ({
            url: "https://example.test/authorize?flow=auto",
            instructions: "Finish in the browser.",
            callback: async () => {
              await new Promise((resolve) => setTimeout(resolve, 250));
              return { type: "success", access: "acc-auto", refresh: "ref-auto", expires: Date.now() + 3600000 };
            },
          }),
        },
      ],
      async loader(getAuth) {
        const auth = await getAuth();
        if (!auth) return {};
        const base = (process.env.MOCK_UPSTREAM || "http://127.0.0.1:9").replace(/\/+$/, "");
        return {
          baseURL: base,
          async fetch(input, init) {
            const url = typeof input === "string" ? input : input.url;
            const headers = new Headers(init?.headers ?? {});
            headers.set("x-mock-key", auth.key || "");
            return fetch(url, { ...init, headers });
          },
        };
      },
    },
  };
}
"#;

async fn start_mock_upstream() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let Ok(read) = socket.read(&mut chunk).await else {
                        return;
                    };
                    if read == 0 {
                        break;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                    let text = String::from_utf8_lossy(&buffer).to_string();
                    if let Some(header_end) = text.find("\r\n\r\n") {
                        let headers = text[..header_end].to_ascii_lowercase();
                        let content_length = headers
                            .lines()
                            .find_map(|line| line.strip_prefix("content-length:"))
                            .and_then(|value| value.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if buffer.len() >= header_end + 4 + content_length {
                            let key = headers
                                .lines()
                                .find_map(|line| line.strip_prefix("x-mock-key:"))
                                .map(str::trim)
                                .unwrap_or("")
                                .to_string();
                            let body = json!({
                                "id": "chatcmpl-mock",
                                "object": "chat.completion",
                                "model": "mock-chat",
                                "choices": [{ "index": 0, "message": { "role": "assistant", "content": format!("hello from mock (key={key})") }, "finish_reason": "stop" }],
                                "usage": { "prompt_tokens": 1, "completion_tokens": 2, "total_tokens": 3 }
                            })
                            .to_string();
                            let response = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                body.len(),
                                body
                            );
                            let _ = socket.write_all(response.as_bytes()).await;
                            let _ = socket.shutdown().await;
                            return;
                        }
                    }
                }
            });
        }
    });
    port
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

#[tokio::test]
#[ignore = "第三方供应商插件接入已下线，仅内置订阅供应商受支持"]
async fn mock_provider_signs_in_lists_models_and_fetches() {
    let temp = tempfile::tempdir().unwrap();
    let config_dir = temp.path().to_path_buf();
    if cached_node(&config_dir).is_none() {
        eprintln!("skipping provider host test: no Node available (set AGENTX_NODE)");
        return;
    }
    // Reuse an explicit AGENTX_NODE path for the manager's cache check as well.
    if std::env::var("AGENTX_NODE").is_err() {
        eprintln!("skipping provider host test: AGENTX_NODE not set");
        return;
    }
    let upstream_port = start_mock_upstream().await;
    std::env::set_var(
        "MOCK_UPSTREAM",
        format!("http://127.0.0.1:{upstream_port}/v1"),
    );

    let plugin_dir = temp.path().join("mock-auth");
    write_mock_plugin(&plugin_dir);
    let store = PluginStore::new(config_dir.clone());
    store.ensure_dirs().unwrap();
    store
        .save(&[PluginEntry {
            spec: plugin_dir.to_string_lossy().to_string(),
            name: "mock-auth".into(),
            source: SourceKind::Local,
            dir: None,
            version: Some("0.1.0".into()),
            off: false,
            options: None,
            added_at_ms: 0,
        }])
        .unwrap();

    let manager = ProviderManager::new(config_dir.clone());
    let client = reqwest::Client::new();
    let catalog = manager.sync(&store, &client).await;
    assert_eq!(catalog.state, "ready", "catalog error: {:?}", catalog.error);
    assert!(
        catalog.providers[0].models.is_empty(),
        "unsigned provider should not list bundled models: {:?}",
        catalog.providers[0].models
    );
    assert_eq!(
        catalog.providers.len(),
        1,
        "providers: {:?}",
        catalog.providers
    );
    let provider = &catalog.providers[0];
    assert_eq!(provider.id, "mock");
    assert_eq!(provider.name, "Mock Provider");
    assert_eq!(provider.methods.len(), 3);
    assert_eq!(provider.methods[0].kind, "api");
    assert_eq!(provider.methods[1].kind, "oauth");
    // Before signing in, the bundled config models are not shown as if they
    // were available.
    assert!(!provider.signed_in);
    assert!(provider.accounts.is_empty());
    assert!(
        provider.models.is_empty(),
        "unsigned provider leaked bundled models: {:?}",
        provider.models
    );

    // Sign in with an API key.
    manager
        .signin_api_key("mock", 0, &json!({}), "sk-test-key", None)
        .await
        .expect("api key sign-in");
    let catalog = manager.catalog();
    let provider = &catalog.providers[0];
    assert!(
        provider.signed_in,
        "provider should be signed in: {provider:?}"
    );
    assert_eq!(
        provider.accounts.len(),
        1,
        "accounts: {:?}",
        provider.accounts
    );
    assert_eq!(provider.models.len(), 1, "models: {:?}", provider.models);
    assert_eq!(provider.models[0].id, "mock-chat");
    assert_eq!(provider.models[0].protocol, "chat");
    let account_key = provider.accounts[0].key.clone();
    assert!(!account_key.is_empty());

    // The loader gives the account's base URL and headers.
    let loaded = manager.load_account("mock", &account_key).await.unwrap();
    assert_eq!(
        loaded.get("baseURL").and_then(|v| v.as_str()),
        Some(format!("http://127.0.0.1:{upstream_port}/v1").as_str())
    );

    // A streaming host fetch reaches the mock upstream with the plugin's
    // own header and streams the answer back.
    let host = manager.host().await.unwrap();
    let body = serde_json::to_vec(&json!({
        "model": "mock-chat",
        "messages": [{ "role": "user", "content": "hi" }]
    }))
    .unwrap();
    let (id, mut rx) = host
        .fetch(json!({
            "provider": "mock",
            "account": account_key,
            "model": "mock-chat",
            "npm": "@ai-sdk/openai-compatible",
            "url": format!("http://127.0.0.1:{upstream_port}/v1/chat/completions"),
            "method": "POST",
            "headers": { "content-type": "application/json" },
            "body": base64::engine::general_purpose::STANDARD.encode(body),
        }))
        .await
        .expect("host fetch");
    let mut status = 0u16;
    let mut received = Vec::new();
    loop {
        let message = tokio::time::timeout(Duration::from_secs(15), rx.recv())
            .await
            .expect("fetch event timeout")
            .expect("fetch channel closed");
        match message {
            HostMessage::Head { status: code, .. } => status = code,
            HostMessage::Chunk(bytes) => {
                received.extend_from_slice(&bytes);
                host.credit(id, bytes.len() as u64 + 64).await;
            }
            HostMessage::Done => break,
            HostMessage::Error(err) => panic!("host fetch failed: {err}"),
        }
    }
    assert_eq!(status, 200);
    let text = String::from_utf8_lossy(&received);
    assert!(
        text.contains("hello from mock (key=sk-test-key)"),
        "body: {text}"
    );
    assert!(text.contains("chatcmpl-mock"));

    // Sign out drops the account and the host lists the provider unsigned.
    manager.signout("mock", &account_key).await.unwrap();
    let catalog = manager.restart(&store, &client).await;
    assert_eq!(catalog.state, "ready", "catalog error: {:?}", catalog.error);
    let provider = &catalog.providers[0];
    assert!(!provider.signed_in);
    assert!(provider.accounts.is_empty());
    assert!(
        provider.models.is_empty(),
        "signed-out provider leaked bundled models: {:?}",
        provider.models
    );
}

fn prepare_mock_workspace() -> Option<(tempfile::TempDir, PluginStore, ProviderManager)> {
    let temp = tempfile::tempdir().unwrap();
    let config_dir = temp.path().to_path_buf();
    if cached_node(&config_dir).is_none() || std::env::var("AGENTX_NODE").is_err() {
        eprintln!("skipping provider host test: no Node available (set AGENTX_NODE)");
        return None;
    }
    let plugin_dir = temp.path().join("mock-auth");
    write_mock_plugin(&plugin_dir);
    let store = PluginStore::new(config_dir.clone());
    store.ensure_dirs().unwrap();
    store
        .save(&[PluginEntry {
            spec: plugin_dir.to_string_lossy().to_string(),
            name: "mock-auth".into(),
            source: SourceKind::Local,
            dir: None,
            version: Some("0.1.0".into()),
            off: false,
            options: None,
            added_at_ms: 0,
        }])
        .unwrap();
    let manager = ProviderManager::new(config_dir);
    Some((temp, store, manager))
}

#[tokio::test]
#[ignore = "第三方供应商插件接入已下线，仅内置订阅供应商受支持"]
async fn mock_oauth_code_and_auto_flows() {
    let Some((_temp, store, manager)) = prepare_mock_workspace() else {
        return;
    };
    let client = reqwest::Client::new();
    let catalog = manager.sync(&store, &client).await;
    assert_eq!(catalog.state, "ready", "catalog error: {:?}", catalog.error);
    assert!(
        catalog.providers[0].models.is_empty(),
        "unsigned provider should not list bundled models: {:?}",
        catalog.providers[0].models
    );

    // OAuth code flow: authorize returns the URL and a session, callback
    // validates the pasted code.
    let auth = manager
        .signin_authorize("mock", 1, &json!({}), None)
        .await
        .unwrap();
    assert_eq!(auth.flow, "code");
    assert!(auth.url.contains("flow=code"), "url: {}", auth.url);
    assert!(!auth.session.is_empty());
    let err = manager
        .signin_callback(&auth.session, "nope")
        .await
        .unwrap_err();
    assert!(err.contains("invalid code"), "unexpected error: {err}");

    let auth = manager
        .signin_authorize("mock", 1, &json!({}), None)
        .await
        .unwrap();
    manager
        .signin_callback(&auth.session, "good-code")
        .await
        .unwrap();
    manager.refresh_provider("mock").await;
    let provider = manager.provider("mock").unwrap();
    assert!(
        provider.signed_in,
        "provider should be signed in: {provider:?}"
    );
    assert_eq!(
        provider.accounts.len(),
        1,
        "accounts: {:?}",
        provider.accounts
    );
    assert_eq!(provider.accounts[0].kind, "oauth");

    // OAuth auto flow: callback resolves when the browser finishes; the
    // manager tracks it in the background and reloads the provider list.
    let auth = manager
        .signin_authorize("mock", 2, &json!({}), None)
        .await
        .unwrap();
    assert_eq!(auth.flow, "auto");
    manager.spawn_signin_wait(auth.session.clone(), "mock".into());
    let mut status = None;
    for _ in 0..60 {
        if let Some(current) = manager.signin_status(&auth.session) {
            if current.status != "waiting" {
                status = Some(current);
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let status = status.expect("auto sign-in should finish");
    assert_eq!(
        status.status, "ok",
        "auto sign-in error: {:?}",
        status.error
    );
    let provider = manager.provider("mock").unwrap();
    assert_eq!(
        provider.accounts.len(),
        2,
        "accounts: {:?}",
        provider.accounts
    );
    assert!(provider
        .accounts
        .iter()
        .all(|account| account.kind == "oauth"));
}
