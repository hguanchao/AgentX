//! Gateway page management API: settings persistence and restart tracking.

use agentx_config::AppConfig;
use agentx_gateway::AppState;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use serde_json::Value;
use tower::ServiceExt;

async fn make_state(dir: &std::path::Path) -> AppState {
    let config_path = dir.join("config.json");
    let cfg = AppConfig::default();
    tokio::fs::write(&config_path, serde_json::to_vec_pretty(&cfg).unwrap())
        .await
        .unwrap();
    AppState::load(config_path, dir.join("usage.jsonl"))
        .await
        .unwrap()
}

async fn send(state: &AppState, request: Request<Body>) -> (StatusCode, Value) {
    let response = agentx_gateway::router(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

fn json_request(method: &str, uri: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn settings_update_validates_persists_and_tracks_restart() {
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path()).await;

    // Serve on an ephemeral loopback port so runtime address tracking is active.
    let addr =
        agentx_gateway::serve_until(state.clone(), "127.0.0.1", 0, std::future::pending::<()>())
            .await
            .unwrap();

    let (status, settings) = send(
        &state,
        Request::get("/api/settings").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(settings["runtimePort"], addr.port());
    assert_eq!(settings["port"], 3426);
    assert_eq!(settings["restartRequired"], true);

    // Move configured port to the running port and update timeout: now in sync.
    let (status, updated) = send(
        &state,
        json_request(
            "PUT",
            "/api/settings",
            serde_json::json!({ "port": addr.port(), "requestTimeoutSecs": 180 }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["port"], addr.port());
    assert_eq!(updated["requestTimeoutSecs"], 180);
    assert_eq!(updated["restartRequired"], false);

    let persisted: Value = serde_json::from_slice(
        &tokio::fs::read(dir.path().join("config.json"))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(persisted["gateway"]["port"], addr.port());
    assert_eq!(persisted["gateway"]["requestTimeoutSecs"], 180);

    // Changing bind/port is persisted but flagged as pending a restart.
    let (status, pending) = send(
        &state,
        json_request(
            "PUT",
            "/api/settings",
            serde_json::json!({ "bind": "::1", "port": 3999 }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pending["bind"], "::1");
    assert_eq!(pending["port"], 3999);
    assert_eq!(pending["runtimeBind"], "127.0.0.1");
    assert_eq!(pending["runtimePort"], addr.port());
    assert_eq!(pending["restartRequired"], true);

    for invalid in [
        serde_json::json!({ "bind": "0.0.0.0" }),
        serde_json::json!({ "bind": "not-an-ip" }),
        serde_json::json!({ "port": 80 }),
        serde_json::json!({ "requestTimeoutSecs": 1 }),
        serde_json::json!({ "apiKey": "short" }),
        serde_json::json!({ "apiKey": "bad key with spaces" }),
    ] {
        let (status, body) = send(&state, json_request("PUT", "/api/settings", invalid)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body["error"].is_string());
    }
}

#[tokio::test]
async fn preferences_validate_new_settings_and_backup_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path()).await;

    for invalid in [
        serde_json::json!({ "uiScale": 80 }),
        serde_json::json!({ "toastDurationMs": 500 }),
        serde_json::json!({ "proxyMode": "manual", "proxyUrl": "" }),
        serde_json::json!({ "proxyMode": "manual", "proxyUrl": "ftp://example.com" }),
    ] {
        let (status, body) = send(&state, json_request("PUT", "/api/preferences", invalid)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }

    let (status, prefs) = send(
        &state,
        json_request(
            "PUT",
            "/api/preferences",
            serde_json::json!({
                "uiScale": 110,
                "reduceMotion": "on",
                "proxyMode": "manual",
                "proxyUrl": "socks5://127.0.0.1:1080"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{prefs}");
    assert_eq!(prefs["uiScale"], 110);
    assert_eq!(prefs["reduceMotion"], "on");
    assert_eq!(prefs["proxyMode"], "manual");
    assert_eq!(prefs["proxyUrl"], "socks5://127.0.0.1:1080");

    // Export writes a self-contained backup into <data>/backups.
    let (status, exported) = send(
        &state,
        Request::post("/api/backup/export")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{exported}");
    assert_eq!(exported["includesCredentials"], false);
    let backup_path = std::path::PathBuf::from(exported["path"].as_str().unwrap());
    let backup: Value =
        serde_json::from_slice(&tokio::fs::read(&backup_path).await.unwrap()).unwrap();
    assert_eq!(backup["format"], "agentx-backup");
    assert_eq!(backup["version"], 1);
    assert_eq!(backup["config"]["preferences"]["uiScale"], 110);

    // Change preferences, then import the backup; file is restored while runtime memory keeps old state.
    let (status, _) = send(
        &state,
        json_request(
            "PUT",
            "/api/preferences",
            serde_json::json!({ "uiScale": 100, "reduceMotion": "system", "proxyMode": "system" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, imported) = send(&state, json_request("POST", "/api/backup/import", backup)).await;
    assert_eq!(status, StatusCode::OK, "{imported}");
    assert_eq!(imported["restartRequired"], true);
    let persisted: Value = serde_json::from_slice(
        &tokio::fs::read(dir.path().join("config.json"))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(persisted["preferences"]["uiScale"], 110);
    assert_eq!(persisted["preferences"]["reduceMotion"], "on");
    assert_eq!(persisted["preferences"]["proxyMode"], "manual");
    assert_eq!(
        persisted["preferences"]["proxyUrl"],
        "socks5://127.0.0.1:1080"
    );

    // Invalid backup payloads are rejected without touching the persisted config.
    let before = tokio::fs::read(dir.path().join("config.json"))
        .await
        .unwrap();
    for invalid in [
        serde_json::json!({ "format": "other", "version": 1, "exportedAtMs": 0, "config": AppConfig::default() }),
        serde_json::json!({ "format": "agentx-backup", "version": 99, "exportedAtMs": 0, "config": AppConfig::default() }),
    ] {
        let (status, body) =
            send(&state, json_request("POST", "/api/backup/import", invalid)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    let after = tokio::fs::read(dir.path().join("config.json"))
        .await
        .unwrap();
    assert_eq!(before, after);
}

#[tokio::test]
async fn usage_query_returns_timeline_and_53_week_heatmap() {
    let dir = tempfile::tempdir().unwrap();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let records = [
        serde_json::json!({
            "timestampMs": now_ms - 1_000,
            "providerId": "p1",
            "model": "m",
            "upstreamModel": "m",
            "stream": true,
            "status": 200,
            "durationMs": 420,
            "promptTokens": 100,
            "completionTokens": 20,
            "totalTokens": 120,
            "cacheReadTokens": 30,
            "cacheWriteTokens": 10,
            "agent": "Claude Code",
            "account": "user@example.com",
            "firstTokenMs": 120,
            "security": { "masked": 2, "warned": 1, "blocked": 0 }
        }),
        serde_json::json!({
            "timestampMs": now_ms - 500,
            "providerId": "p1",
            "model": "m",
            "upstreamModel": "m",
            "stream": false,
            "status": 502,
            "durationMs": 900,
            "promptTokens": 50,
            "completionTokens": 0,
            "totalTokens": 50,
            "cacheReadTokens": 0,
            "cacheWriteTokens": 0,
            "error": "upstream failed"
        }),
    ];
    let mut body = String::new();
    for record in &records {
        body.push_str(&record.to_string());
        body.push('\n');
    }
    tokio::fs::write(dir.path().join("usage.jsonl"), body)
        .await
        .unwrap();
    let state = make_state(dir.path()).await;

    for (range, expected_buckets) in [("24h", 24), ("7d", 7), ("30d", 30)] {
        let (status, usage) = send(
            &state,
            Request::get(format!("/api/usage?range={range}&tzOffsetMinutes=480"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(usage["totalRequests"], 2);
        assert_eq!(usage["successRequests"], 1);
        assert_eq!(usage["successDurationMs"], 420);
        assert_eq!(usage["avgDurationMs"], 420);
        assert_eq!(usage["securityMasked"], 2);
        assert_eq!(usage["securityWarned"], 1);
        assert_eq!(usage["securityBlocked"], 0);
        assert_eq!(
            usage["timeline"].as_array().unwrap().len(),
            expected_buckets
        );
        assert_eq!(usage["heatmap"].as_array().unwrap().len(), 371);
        assert_eq!(usage["byProvider"][0]["successRequests"], 1);
        assert_eq!(usage["byProvider"][0]["successDurationMs"], 420);
    }

    let (status, first_page) = send(
        &state,
        Request::get("/api/usage/requests?range=24h&tzOffsetMinutes=480&limit=1&offset=0")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first_page["total"], 2);
    let first_items = first_page["items"].as_array().unwrap();
    assert_eq!(first_items.len(), 1);
    assert_eq!(first_items[0]["timestampMs"], now_ms - 500);
    assert_eq!(first_items[0]["error"], "upstream failed");

    let (status, second_page) = send(
        &state,
        Request::get("/api/usage/requests?range=24h&tzOffsetMinutes=480&limit=1&offset=1")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let second_items = second_page["items"].as_array().unwrap();
    assert_eq!(second_items.len(), 1);
    assert_eq!(second_items[0]["timestampMs"], now_ms - 1_000);
    assert_eq!(second_items[0]["agent"], "Claude Code");
    assert_eq!(second_items[0]["account"], "user@example.com");
    assert_eq!(second_items[0]["firstTokenMs"], 120);

    let (status, masked_page) = send(
        &state,
        Request::get(
            "/api/usage/requests?range=24h&tzOffsetMinutes=480&limit=50&offset=0&security=masked",
        )
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(masked_page["total"], 1);
    assert_eq!(masked_page["items"][0]["timestampMs"], now_ms - 1_000);

    let (status, blocked_page) = send(
        &state,
        Request::get(
            "/api/usage/requests?range=24h&tzOffsetMinutes=480&limit=50&offset=0&security=blocked",
        )
        .body(Body::empty())
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(blocked_page["total"], 0);
}

#[tokio::test]
async fn agent_api_connects_switches_and_restores_claude_code_config() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let settings_path = home.join(".claude").join("settings.json");
    tokio::fs::create_dir_all(settings_path.parent().unwrap())
        .await
        .unwrap();
    let original = "{\n  \"theme\": \"dark\",\n  \"env\": {\"CUSTOM_FLAG\": \"1\"}\n}\n";
    tokio::fs::write(&settings_path, original).await.unwrap();

    let config_path = dir.path().join("config.json");
    let cfg = AppConfig::default();
    tokio::fs::write(&config_path, serde_json::to_vec_pretty(&cfg).unwrap())
        .await
        .unwrap();
    let state = AppState::load_with_agent_home(config_path, dir.path().join("usage.jsonl"), home)
        .await
        .unwrap();
    let addr =
        agentx_gateway::serve_until(state.clone(), "127.0.0.1", 0, std::future::pending::<()>())
            .await
            .unwrap();
    let expected_base = format!("http://127.0.0.1:{}", addr.port());

    // Initial list includes every supported agent; Claude Code is detected.
    let (status, agents) = send(
        &state,
        Request::get("/api/agents").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(agents.as_array().unwrap().len(), 7);
    for id in ["pi", "zcode", "qoder", "workbuddy"] {
        assert!(
            agents
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["id"] == id),
            "missing agent {id}"
        );
    }
    let claude = agents
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == "claude-code")
        .unwrap();
    assert_eq!(claude["detected"], true);
    assert_eq!(claude["connected"], false);
    assert_eq!(claude["backupAvailable"], false);

    // Connect writes the runtime gateway address and the current AgentX API key.
    let (status, connected) = send(
        &state,
        json_request(
            "POST",
            "/api/agents/claude-code/connect",
            serde_json::json!({ "model": "gpt-4o-mini" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(connected["connected"], true);
    assert_eq!(connected["model"], "gpt-4o-mini");
    assert_eq!(connected["baseUrl"], expected_base);
    assert_eq!(connected["backupAvailable"], true);

    let api_key = send(
        &state,
        Request::get("/api/settings").body(Body::empty()).unwrap(),
    )
    .await
    .1["apiKey"]
        .as_str()
        .unwrap()
        .to_string();
    let document: Value =
        serde_json::from_str(&tokio::fs::read_to_string(&settings_path).await.unwrap()).unwrap();
    assert_eq!(document["theme"], "dark");
    assert_eq!(document["env"]["CUSTOM_FLAG"], "1");
    assert_eq!(document["env"]["ANTHROPIC_BASE_URL"], expected_base);
    assert_eq!(
        document["env"]["ANTHROPIC_AUTH_TOKEN"],
        format!("{api_key}-agentx-claude-code")
    );
    assert_eq!(document["model"], "gpt-4o-mini");
    assert!(dir
        .path()
        .join("agent-backups")
        .join("claude-code.json")
        .is_file());

    // Switching model keeps the original backup for restore.
    let (status, switched) = send(
        &state,
        json_request(
            "POST",
            "/api/agents/claude-code/model",
            serde_json::json!({ "model": "deepseek-chat" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(switched["model"], "deepseek-chat");
    assert_eq!(switched["backupAvailable"], true);

    // Disconnect restores the original file and removes the backup.
    let (status, restored) = send(
        &state,
        Request::post("/api/agents/claude-code/disconnect")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(restored["connected"], false);
    assert_eq!(restored["backupAvailable"], false);
    assert_eq!(
        tokio::fs::read_to_string(&settings_path).await.unwrap(),
        original
    );
    assert!(!dir
        .path()
        .join("agent-backups")
        .join("claude-code.json")
        .exists());

    // Validation errors: empty model → 400, unknown agent → 404, no backup → 400.
    let (status, body) = send(
        &state,
        json_request(
            "POST",
            "/api/agents/claude-code/connect",
            serde_json::json!({ "model": "   " }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].is_string());

    let (status, _) = send(
        &state,
        json_request(
            "POST",
            "/api/agents/unknown/connect",
            serde_json::json!({ "model": "m" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send(
        &state,
        Request::post("/api/agents/claude-code/disconnect")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn codex_connect_generates_model_catalog_and_restores_it() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let codex_dir = home.join(".codex");
    tokio::fs::create_dir_all(&codex_dir).await.unwrap();
    let config_toml = codex_dir.join("config.toml");
    let original = "model_provider = \"magpie\"\nmodel = \"dafeiyu/gpt-6.3-astra\"\nmodel_catalog_json = \"magpie-models.json\"\n\n[model_providers.magpie]\nname = \"Magpie\"\nbase_url = \"http://127.0.0.1:3425/v1\"\n";
    tokio::fs::write(&config_toml, original).await.unwrap();
    let magpie_catalog = codex_dir.join("magpie-models.json");
    tokio::fs::write(&magpie_catalog, "{\"models\":[]}\n")
        .await
        .unwrap();

    let config_path = dir.path().join("config.json");
    let cfg = AppConfig::default();
    tokio::fs::write(&config_path, serde_json::to_vec_pretty(&cfg).unwrap())
        .await
        .unwrap();
    let state = AppState::load_with_agent_home(config_path, dir.path().join("usage.jsonl"), home)
        .await
        .unwrap();
    let addr =
        agentx_gateway::serve_until(state.clone(), "127.0.0.1", 0, std::future::pending::<()>())
            .await
            .unwrap();
    let expected_base = format!("http://127.0.0.1:{}", addr.port());

    let (status, _) = send(
        &state,
        json_request(
            "POST",
            "/api/providers",
            serde_json::json!({
                "id": "demo",
                "name": "Demo",
                "protocol": "openai",
                "baseUrl": "https://api.example.com/v1",
                "apiKey": "sk-demo",
                "models": ["gpt-4o-mini", "claude-sonnet-4-5"],
                "modelMap": { "deepseek-chat": "gpt-4o-mini" },
                "enabled": true
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // Before connecting, the card already knows Codex has two files to manage.
    let (_, agents) = send(
        &state,
        Request::get("/api/agents").body(Body::empty()).unwrap(),
    )
    .await;
    let codex = agents
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == "codex")
        .unwrap();
    assert_eq!(codex["detected"], true);
    assert_eq!(codex["connected"], false);
    let files = codex["configFiles"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert!(files[0].as_str().unwrap().ends_with("config.toml"));
    assert!(files[1].as_str().unwrap().ends_with("agentx-models.json"));

    // Connecting rewrites config.toml and generates agentx-models.json from enabled models.
    let (status, connected) = send(
        &state,
        json_request(
            "POST",
            "/api/agents/codex/connect",
            serde_json::json!({ "model": "demo/deepseek-chat" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(connected["connected"], true);
    assert_eq!(connected["model"], "demo/deepseek-chat");
    assert_eq!(connected["baseUrl"], format!("{expected_base}/v1"));
    assert_eq!(connected["configFiles"].as_array().unwrap().len(), 2);

    let text = tokio::fs::read_to_string(&config_toml).await.unwrap();
    assert!(text.contains("model_provider = \"agentx\""));
    assert!(text.contains("model = \"demo/deepseek-chat\""));
    assert!(text.contains("model_catalog_json = "));
    assert!(text.contains("agentx-models.json"));
    assert!(text.contains("[model_providers.agentx]"));
    assert!(text.contains(&format!("base_url = \"{expected_base}/v1\"")));
    assert!(!text.contains("dafeiyu/gpt-6.3-astra\nmodel_catalog"));

    let catalog: Value = serde_json::from_str(
        &tokio::fs::read_to_string(codex_dir.join("agentx-models.json"))
            .await
            .unwrap(),
    )
    .unwrap();
    let entries = catalog["models"].as_array().unwrap();
    let slugs: Vec<&str> = entries
        .iter()
        .map(|entry| entry["slug"].as_str().unwrap())
        .collect();
    assert_eq!(
        slugs,
        vec![
            "demo/gpt-4o-mini",
            "demo/claude-sonnet-4-5",
            "demo/deepseek-chat"
        ]
    );
    assert!(entries.iter().all(|entry| entry["base_instructions"]
        .as_str()
        .is_some_and(|v| !v.is_empty())));
    assert_eq!(entries[0]["priority"], 1);
    assert_eq!(entries[2]["priority"], 3);

    // Switching models keeps the catalog and the original backup.
    let (status, switched) = send(
        &state,
        json_request(
            "POST",
            "/api/agents/codex/model",
            serde_json::json!({ "model": "demo/gpt-4o-mini" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(switched["model"], "demo/gpt-4o-mini");
    assert_eq!(switched["backupAvailable"], true);
    let catalog: Value = serde_json::from_str(
        &tokio::fs::read_to_string(codex_dir.join("agentx-models.json"))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(catalog["models"].as_array().unwrap().len(), 3);

    // Disconnecting restores config.toml, removes AgentX's catalog, and leaves others alone.
    let (status, restored) = send(
        &state,
        Request::post("/api/agents/codex/disconnect")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(restored["connected"], false);
    assert_eq!(
        tokio::fs::read_to_string(&config_toml).await.unwrap(),
        original
    );
    assert!(!codex_dir.join("agentx-models.json").exists());
    assert_eq!(
        tokio::fs::read_to_string(&magpie_catalog).await.unwrap(),
        "{\"models\":[]}\n"
    );
}

#[tokio::test]
async fn inference_routes_require_api_key_and_saving_rotates_it() {
    let dir = tempfile::tempdir().unwrap();
    let state = make_state(dir.path()).await;
    let first = state
        .config_snapshot()
        .await
        .gateway
        .api_key
        .expect("load_or_init should generate a gateway API key");
    assert!(first.starts_with("sk-"));

    let models = || Request::get("/v1/models").body(Body::empty()).unwrap();

    // Missing / wrong keys are rejected.
    let (status, _) = send(&state, models()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = send(
        &state,
        Request::get("/v1/models")
            .header(header::AUTHORIZATION, "Bearer wrong-key")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Bearer, x-api-key and Gemini-style ?key= are all accepted.
    let (status, body) = send(
        &state,
        Request::get("/v1/models")
            .header(header::AUTHORIZATION, format!("Bearer {first}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["object"], "list");

    let (status, _) = send(
        &state,
        Request::get("/v1/models")
            .header("x-api-key", &first)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = send(
        &state,
        Request::get(format!("/v1/models?key={first}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Saving a fresh key through PUT /api/settings immediately invalidates the old one.
    let second = "agentx-0123456789abcdef0123456789abcdef".to_string();
    let (status, settings) = send(
        &state,
        json_request(
            "PUT",
            "/api/settings",
            serde_json::json!({ "apiKey": second }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(settings["apiKey"].as_str(), Some(second.as_str()));
    assert_ne!(second, first);

    let (status, _) = send(
        &state,
        Request::get("/v1/models")
            .header(header::AUTHORIZATION, format!("Bearer {first}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = send(
        &state,
        Request::get("/v1/models")
            .header(header::AUTHORIZATION, format!("Bearer {second}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn rotating_gateway_key_rewrites_connected_agents() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let settings_path = home.join(".claude").join("settings.json");
    tokio::fs::create_dir_all(settings_path.parent().unwrap())
        .await
        .unwrap();
    tokio::fs::write(&settings_path, "{}\n").await.unwrap();
    let config_path = dir.path().join("config.json");
    let mut cfg = AppConfig::default();
    cfg.gateway.api_key = Some("sk-initial-0123456789abcdef".to_string());
    tokio::fs::write(&config_path, serde_json::to_vec_pretty(&cfg).unwrap())
        .await
        .unwrap();
    let state = AppState::load_with_agent_home(config_path, dir.path().join("usage.jsonl"), home)
        .await
        .unwrap();

    let (status, connected) = send(
        &state,
        json_request(
            "POST",
            "/api/agents/claude-code/connect",
            serde_json::json!({ "model": "deepseek-chat" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(connected["connected"], true);

    let rotated = "sk-rotated-0123456789abcdef";
    let (status, _) = send(
        &state,
        json_request("PUT", "/api/settings", serde_json::json!({ "apiKey": rotated })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let document: Value =
        serde_json::from_str(&tokio::fs::read_to_string(&settings_path).await.unwrap()).unwrap();
    assert_eq!(
        document["env"]["ANTHROPIC_AUTH_TOKEN"],
        format!("{rotated}-agentx-claude-code")
    );
    assert_eq!(document["env"]["ANTHROPIC_API_KEY"], format!("{rotated}-agentx-claude-code"));
    assert_eq!(document["model"], "deepseek-chat");

    let (status, agents) = send(
        &state,
        Request::get("/api/agents").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let claude = agents
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == "claude-code")
        .unwrap();
    assert_eq!(claude["connected"], true);
    assert_eq!(claude["model"], "deepseek-chat");
}

#[tokio::test]
async fn renaming_provider_updates_connected_agent_model_id() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let settings_path = home.join(".claude").join("settings.json");
    tokio::fs::create_dir_all(settings_path.parent().unwrap())
        .await
        .unwrap();
    tokio::fs::write(&settings_path, "{}\n").await.unwrap();
    let config_path = dir.path().join("config.json");
    let mut cfg = AppConfig::default();
    cfg.gateway.api_key = Some("sk-initial-0123456789abcdef".to_string());
    tokio::fs::write(&config_path, serde_json::to_vec_pretty(&cfg).unwrap())
        .await
        .unwrap();
    let state = AppState::load_with_agent_home(config_path, dir.path().join("usage.jsonl"), home)
        .await
        .unwrap();

    let (status, created) = send(
        &state,
        json_request(
            "POST",
            "/api/providers",
            serde_json::json!({
                "id": "old",
                "name": "Old",
                "baseUrl": "https://example.com/v1",
                "apiKey": "sk-upstream-123456",
                "models": ["m1"]
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["id"], "old");

    let (status, connected) = send(
        &state,
        json_request(
            "POST",
            "/api/agents/claude-code/connect",
            serde_json::json!({ "model": "old/m1" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(connected["model"], "old/m1");

    let (status, updated) = send(
        &state,
        json_request("PUT", "/api/providers/old", serde_json::json!({ "id": "new" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["id"], "new");

    let document: Value =
        serde_json::from_str(&tokio::fs::read_to_string(&settings_path).await.unwrap()).unwrap();
    assert_eq!(document["model"], "new/m1");
    let (status, agents) = send(
        &state,
        Request::get("/api/agents").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let claude = agents
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == "claude-code")
        .unwrap();
    assert_eq!(claude["connected"], true);
    assert_eq!(claude["model"], "new/m1");
}
