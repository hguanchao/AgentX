//! End-to-end HTTP matrix tests: 4 inbound protocols x 4 upstream protocols.
//! All upstreams are local mock axum servers bound to 127.0.0.1 ephemeral ports.

use std::collections::HashMap;

use agentx_config::{AppConfig, ProviderConfig};
use agentx_core::codec::{decode_response, StreamDecoder};
use agentx_core::ir::StreamEvent;
use agentx_core::Protocol;
use agentx_gateway::AppState;
use axum::body::Body;
use axum::extract::Path;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use serde_json::{json, Value};
use tokio::net::TcpListener;

const TEST_GATEWAY_KEY: &str = "agentx-test-gateway-key";

fn gateway_client() -> reqwest::Client {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::AUTHORIZATION,
        format!("Bearer {TEST_GATEWAY_KEY}").parse().unwrap(),
    );
    reqwest::Client::builder()
        .default_headers(headers)
        .build()
        .unwrap()
}

fn provider_for(id: &str, proto: Protocol, base_url: &str, api_key: &str) -> ProviderConfig {
    ProviderConfig {
        id: id.to_string(),
        name: id.to_string(),
        protocol: proto,
        base_url: base_url.to_string(),
        base_urls: HashMap::new(),
        auth_mode: agentx_config::AuthMode::ApiKey,
        subscription_kind: None,
        api_keys: vec![api_key.to_string()],
        accounts: Vec::new(),
        models: vec!["shared-model".to_string()],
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

fn sse_response(events: Vec<(&str, String)>) -> Response {
    let mut body = String::new();
    for (event_name, data) in events {
        if event_name.is_empty() {
            body.push_str(&format!("data: {data}\n\n"));
        } else {
            body.push_str(&format!("event: {event_name}\ndata: {data}\n\n"));
        }
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .body(Body::from(body))
        .unwrap()
}

/// Builds a mock upstream router speaking `proto` on standard paths.
fn mock_upstream_router(proto: Protocol, with_tool: bool) -> Router {
    match proto {
        Protocol::OpenAi => {
            let path = if with_tool {
                "/oai-tool/v1/chat/completions"
            } else {
                "/oai/v1/chat/completions"
            };
            Router::new().route(
                path,
                post(move |req: axum::extract::Request| async move {
                    if req.headers().get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer key-oai") {
                        return (StatusCode::UNAUTHORIZED, "bad auth").into_response();
                    }
                    let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                    let v: Value = serde_json::from_slice(&bytes).unwrap();
                    let stream = v.get("stream").and_then(Value::as_bool).unwrap_or(false);

                    if !stream {
                        let message = if with_tool {
                            json!({
                                "role": "assistant",
                                "content": "Checking weather",
                                "tool_calls": [{ "id": "call_w1", "type": "function", "function": { "name": "get_weather", "arguments": "{\"city\":\"Paris\"}" } }]
                            })
                        } else {
                            json!({ "role": "assistant", "content": "Hello world" })
                        };
                        return axum::Json(json!({
                            "id": "chatcmpl-m",
                            "object": "chat.completion",
                            "model": "upstream-name",
                            "choices": [{ "index": 0, "message": message, "finish_reason": if with_tool { "tool_calls" } else { "stop" } }],
                            "usage": { "prompt_tokens": 30, "completion_tokens": 15, "total_tokens": 45 }
                        }))
                        .into_response();
                    }

                    let chunks = if with_tool {
                        vec![
                            json!({"id":"c","model":"upstream-name","choices":[{"index":0,"delta":{"content":"Checking weather"}}]}).to_string(),
                            json!({"id":"c","model":"upstream-name","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_w1","type":"function","function":{"name":"get_weather","arguments":"{\"city\":"}}]}}]}).to_string(),
                            json!({"id":"c","model":"upstream-name","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"Paris\"}"}}]}}]}).to_string(),
                        ]
                    } else {
                        vec![
                            json!({"id":"c","model":"upstream-name","choices":[{"index":0,"delta":{"content":"Hello "}}]}).to_string(),
                            json!({"id":"c","model":"upstream-name","choices":[{"index":0,"delta":{"content":"world"}}]}).to_string(),
                        ]
                    };

                    let mut events: Vec<(&str, String)> = chunks.into_iter().map(|c| ("", c)).collect();
                    events.push(("", json!({"id":"c","model":"upstream-name","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}).to_string()));
                    events.push(("", json!({"id":"c","model":"upstream-name","choices":[],"usage":{"prompt_tokens":30,"completion_tokens":15,"total_tokens":45}}).to_string()));
                    events.push(("", "[DONE]".into()));
                    let body_str = events
                        .iter()
                        .map(|(_, d)| format!("data: {d}\n\n"))
                        .collect::<String>();
                    Response::builder().status(StatusCode::OK).header(header::CONTENT_TYPE, "text/event-stream").body(Body::from(body_str)).unwrap()
                }),
            )
        }
        Protocol::Responses => {
            let path = if with_tool {
                "/res-tool/v1/responses"
            } else {
                "/res/v1/responses"
            };
            Router::new().route(
                path,
                post(move |req: axum::extract::Request| async move {
                    if req.headers().get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer key-res") {
                        return (StatusCode::UNAUTHORIZED, "bad auth").into_response();
                    }
                    let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                    let v: Value = serde_json::from_slice(&bytes).unwrap();
                    let stream = v.get("stream").and_then(Value::as_bool).unwrap_or(false);

                    let output = if with_tool {
                        json!([
                            { "type": "message", "id": "msg_1", "status": "completed", "role": "assistant", "content": [{ "type": "output_text", "text": "Checking weather", "annotations": [] }] },
                            { "type": "function_call", "id": "fc_1", "call_id": "call_w1", "name": "get_weather", "arguments": "{\"city\":\"Paris\"}", "status": "completed" }
                        ])
                    } else {
                        json!([
                            { "type": "message", "id": "msg_1", "status": "completed", "role": "assistant", "content": [{ "type": "output_text", "text": "Hello world", "annotations": [] }] }
                        ])
                    };

                    if !stream {
                        return axum::Json(json!({
                            "id": "resp_m", "object": "response", "created_at": 1, "status": "completed", "model": "upstream-name",
                            "output": output,
                            "usage": { "input_tokens": 30, "output_tokens": 15, "total_tokens": 45 }
                        }))
                        .into_response();
                    }

                    let mut evs = vec![
                        ("response.created", json!({"type":"response.created","response":{"id":"resp_m","object":"response","status":"in_progress","model":"upstream-name","output":[]}}).to_string()),
                        ("response.output_item.added", json!({"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":"msg_1","role":"assistant","content":[]}}).to_string()),
                        ("response.output_text.delta", json!({"type":"response.output_text.delta","item_id":"msg_1","output_index":0,"delta":"Hello "}).to_string()),
                        ("response.output_text.delta", json!({"type":"response.output_text.delta","item_id":"msg_1","output_index":0,"delta":"world"}).to_string()),
                        ("response.output_item.done", json!({"type":"response.output_item.done","output_index":0,"item":{"type":"message","id":"msg_1","role":"assistant","content":[{"type":"output_text","text":"Hello world"}]}}).to_string()),
                    ];
                    if with_tool {
                        evs.push(("response.output_item.added", json!({"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","id":"fc_1","call_id":"call_w1","name":"get_weather","arguments":""}}).to_string()));
                        evs.push(("response.function_call_arguments.delta", json!({"type":"response.function_call_arguments.delta","item_id":"fc_1","delta":"{\"city\":\"Paris\"}"}).to_string()));
                        evs.push(("response.output_item.done", json!({"type":"response.output_item.done","output_index":1,"item":{"type":"function_call","id":"fc_1","call_id":"call_w1","name":"get_weather","arguments":"{\"city\":\"Paris\"}"}}).to_string()));
                    }
                    evs.push(("response.completed", json!({"type":"response.completed","response":{"id":"resp_m","object":"response","status":"completed","model":"upstream-name","output":[],"usage":{"input_tokens":30,"output_tokens":15,"total_tokens":45}}}).to_string()));
                    sse_response(evs)
                }),
            )
        }
        Protocol::Anthropic => {
            let path = if with_tool {
                "/ant-tool/v1/messages"
            } else {
                "/ant/v1/messages"
            };
            Router::new().route(
                path,
                post(move |req: axum::extract::Request| async move {
                    let ok_key = req.headers().get("x-api-key").and_then(|v| v.to_str().ok()) == Some("key-ant");
                    let ok_ver = req.headers().get("anthropic-version").and_then(|v| v.to_str().ok()) == Some("2023-06-01");
                    if !ok_key || !ok_ver {
                        return (StatusCode::UNAUTHORIZED, "bad auth").into_response();
                    }
                    let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
                    let v: Value = serde_json::from_slice(&bytes).unwrap();
                    assert!(v.get("max_tokens").is_some(), "Anthropic request missing max_tokens");
                    let stream = v.get("stream").and_then(Value::as_bool).unwrap_or(false);

                    if !stream {
                        let mut content = if with_tool {
                            vec![json!({"type":"text","text":"Checking weather"})]
                        } else {
                            vec![]
                        };
                        if with_tool {
                            content.push(json!({"type":"tool_use","id":"toolu_1","name":"get_weather","input":{"city":"Paris"}}));
                        } else {
                            content.push(json!({"type":"text","text":"Hello world"}));
                        }
                        return axum::Json(json!({
                            "id": "msg_m", "type": "message", "role": "assistant", "model": "upstream-name",
                            "content": content,
                            "stop_reason": if with_tool { "tool_use" } else { "end_turn" },
                            "stop_sequence": null,
                            "usage": { "input_tokens": 30, "output_tokens": 15 }
                        }))
                        .into_response();
                    }

                    let mut evs = vec![
                        ("message_start", json!({"type":"message_start","message":{"id":"msg_m","type":"message","role":"assistant","model":"upstream-name","content":[],"usage":{"input_tokens":30,"output_tokens":1}}}).to_string()),
                        ("content_block_start", json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}).to_string()),
                        ("content_block_delta", json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello "}}).to_string()),
                        ("content_block_delta", json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"world"}}).to_string()),
                        ("content_block_stop", json!({"type":"content_block_stop","index":0}).to_string()),
                    ];
                    if with_tool {
                        evs.push(("content_block_start", json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_1","name":"get_weather","input":{}}}).to_string()));
                        evs.push(("content_block_delta", json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"city\":\"Paris\"}"}}).to_string()));
                        evs.push(("content_block_stop", json!({"type":"content_block_stop","index":1}).to_string()));
                    }
                    evs.push(("message_delta", json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":15}}).to_string()));
                    evs.push(("message_stop", json!({"type":"message_stop"}).to_string()));
                    sse_response(evs)
                }),
            )
        }
        Protocol::Gemini => {
            let prefix = if with_tool { "gem-tool" } else { "gem" };
            Router::new().route(
                &format!("/{prefix}/v1beta/models/{{*action}}"),
                post(move |Path(action): Path<String>, req: axum::extract::Request| {
                    async move {
                        if req.headers().get("x-goog-api-key").and_then(|v| v.to_str().ok()) != Some("key-gem") {
                            return (StatusCode::UNAUTHORIZED, "bad auth").into_response();
                        }
                        let is_stream = action.contains("streamGenerateContent");
                        let parts = if with_tool {
                            json!([
                                { "text": "Checking weather" },
                                { "functionCall": { "name": "get_weather", "args": { "city": "Paris" } } }
                            ])
                        } else {
                            json!([{ "text": "Hello world" }])
                        };

                        if !is_stream {
                            return axum::Json(json!({
                                "candidates": [{ "content": { "role": "model", "parts": parts }, "finishReason": "STOP", "index": 0 }],
                                "usageMetadata": { "promptTokenCount": 30, "candidatesTokenCount": 15, "totalTokenCount": 45 }
                            }))
                            .into_response();
                        }

                        let mut evs = vec![
                            ("", json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"Hello "}]}}]}).to_string()),
                            ("", json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"world"}]}}]}).to_string()),
                        ];
                        if with_tool {
                            evs.push(("", json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"functionCall":{"name":"get_weather","args":{"city":"Paris"}}}]}}]}).to_string()));
                        }
                        evs.push(("", json!({"candidates":[{"index":0,"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":30,"candidatesTokenCount":15,"totalTokenCount":45}}).to_string()));
                        sse_response(evs)
                    }
                }),
            )
        }
    }
}

async fn spawn_router(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

async fn spawn_all_mock_upstreams(with_tool: bool) -> (String, String, String, String) {
    let root = if with_tool { "-tool" } else { "" };
    let oai = spawn_router(mock_upstream_router(Protocol::OpenAi, with_tool)).await;
    let res = spawn_router(mock_upstream_router(Protocol::Responses, with_tool)).await;
    let ant = spawn_router(mock_upstream_router(Protocol::Anthropic, with_tool)).await;
    let gem = spawn_router(mock_upstream_router(Protocol::Gemini, with_tool)).await;
    (
        format!("{oai}/oai{root}/v1"),
        format!("{res}/res{root}/v1"),
        format!("{ant}/ant{root}"),
        format!("{gem}/gem{root}/v1beta"),
    )
}

struct GatewayHarness {
    base_url: String,
    _dir: tempfile::TempDir,
}

async fn start_gateway_with(picked: Protocol, with_tool: bool) -> GatewayHarness {
    let (oai, res, ant, gem) = spawn_all_mock_upstreams(with_tool).await;
    let (id, proto, base_url, key) = match picked {
        Protocol::OpenAi => ("p-oai", Protocol::OpenAi, oai, "key-oai"),
        Protocol::Responses => ("p-res", Protocol::Responses, res, "key-res"),
        Protocol::Anthropic => ("p-ant", Protocol::Anthropic, ant, "key-ant"),
        Protocol::Gemini => ("p-gem", Protocol::Gemini, gem, "key-gem"),
    };
    // Disable other providers so routing always targets `picked`.
    let mut other = vec![
        provider_for(
            "p-oai",
            Protocol::OpenAi,
            "http://127.0.0.1:1/v1",
            "key-oai",
        ),
        provider_for(
            "p-res",
            Protocol::Responses,
            "http://127.0.0.1:1/v1",
            "key-res",
        ),
        provider_for(
            "p-ant",
            Protocol::Anthropic,
            "http://127.0.0.1:1",
            "key-ant",
        ),
        provider_for("p-gem", Protocol::Gemini, "http://127.0.0.1:1", "key-gem"),
    ];
    for p in other.iter_mut() {
        p.enabled = false;
    }
    let chosen = provider_for(id, proto, &base_url, key);
    other.retain(|p| p.id != id);
    let mut providers = vec![chosen];
    providers.extend(other);

    let mut cfg = AppConfig {
        providers,
        ..AppConfig::default()
    };
    cfg.gateway.api_key = Some(TEST_GATEWAY_KEY.to_string());
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("config.json");
    tokio::fs::write(&cfg_path, serde_json::to_vec_pretty(&cfg).unwrap())
        .await
        .unwrap();
    let state = AppState::load(cfg_path, dir.path().join("usage.jsonl"))
        .await
        .unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, agentx_gateway::router(state))
            .await
            .unwrap();
    });
    GatewayHarness {
        base_url: format!("http://{addr}"),
        _dir: dir,
    }
}

fn inbound_url_and_body(
    gw_base: &str,
    proto: Protocol,
    model: &str,
    stream: bool,
) -> (String, Value) {
    match proto {
        Protocol::OpenAi => (
            format!("{gw_base}/v1/chat/completions"),
            json!({ "model": model, "messages": [{ "role": "user", "content": "Say hello" }], "stream": stream }),
        ),
        Protocol::Responses => (
            format!("{gw_base}/v1/responses"),
            json!({ "model": model, "input": "Say hello", "stream": stream }),
        ),
        Protocol::Anthropic => (
            format!("{gw_base}/v1/messages"),
            json!({ "model": model, "max_tokens": 200, "messages": [{ "role": "user", "content": "Say hello" }], "stream": stream }),
        ),
        Protocol::Gemini => {
            let action = if stream {
                "streamGenerateContent?alt=sse"
            } else {
                "generateContent"
            };
            (
                format!("{gw_base}/v1beta/models/{model}:{action}"),
                json!({ "contents": [{ "role": "user", "parts": [{ "text": "Say hello" }] }] }),
            )
        }
    }
}

#[tokio::test]
async fn non_stream_cross_protocol_matrix_4x4() {
    let client = gateway_client();
    for up in [
        Protocol::OpenAi,
        Protocol::Responses,
        Protocol::Anthropic,
        Protocol::Gemini,
    ] {
        let gw = start_gateway_with(up, false).await;
        for cl in [
            Protocol::OpenAi,
            Protocol::Responses,
            Protocol::Anthropic,
            Protocol::Gemini,
        ] {
            let (url, body) = inbound_url_and_body(&gw.base_url, cl, "shared-model", false);
            let resp = client.post(&url).json(&body).send().await.unwrap();
            assert_eq!(
                resp.status(),
                StatusCode::OK,
                "status {up} -> {cl} url={url}"
            );
            let ct = resp
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            assert!(
                ct.contains("application/json"),
                "content-type for {up}->{cl}: {ct}"
            );
            let json: Value = resp.json().await.unwrap();
            let ir = decode_response(cl, &json)
                .unwrap_or_else(|e| panic!("decode {up}->{cl} response failed: {e} ({json})"));
            assert_eq!(ir.text, "Hello world", "text mismatch {up}->{cl}: {json}");
            assert_eq!(ir.usage.prompt_tokens, 30, "prompt tokens {up}->{cl}");
            assert_eq!(
                ir.usage.completion_tokens, 15,
                "completion tokens {up}->{cl}"
            );
        }
    }
}

fn extract_stream_usage_and_text(inbound: Protocol, raw_sse: &str) -> (String, u64, u64, bool) {
    let mut dec = StreamDecoder::for_protocol(inbound);
    let mut text = String::new();
    let mut prompt = 0u64;
    let mut completion = 0u64;
    let mut saw_terminal = false;

    let mut consume = |evs: Vec<StreamEvent>| {
        for ev in evs {
            match ev {
                StreamEvent::TextDelta { text: t, .. } => text.push_str(&t),
                StreamEvent::MessageStop => saw_terminal = true,
                StreamEvent::MessageDelta { usage: Some(u), .. } => {
                    if u.prompt_tokens > 0 {
                        prompt = u.prompt_tokens;
                    }
                    if u.completion_tokens > 0 {
                        completion = u.completion_tokens;
                    }
                }
                _ => {}
            }
        }
    };

    for line in raw_sse.lines() {
        if let Some(rest) = line.strip_prefix("data:") {
            let data = rest.trim();
            if !data.is_empty() {
                let evs = dec.push_data(data);
                consume(evs);
            }
        }
    }
    let tail = dec.finish();
    consume(tail);
    (text, prompt, completion, saw_terminal)
}

#[tokio::test]
async fn stream_cross_protocol_matrix_4x4() {
    let client = gateway_client();
    for up in [
        Protocol::OpenAi,
        Protocol::Responses,
        Protocol::Anthropic,
        Protocol::Gemini,
    ] {
        let gw = start_gateway_with(up, false).await;
        for cl in [
            Protocol::OpenAi,
            Protocol::Responses,
            Protocol::Anthropic,
            Protocol::Gemini,
        ] {
            let (url, body) = inbound_url_and_body(&gw.base_url, cl, "shared-model", true);
            let resp = client.post(&url).json(&body).send().await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "stream status {up}->{cl}");
            let ct = resp
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            assert!(
                ct.contains("text/event-stream"),
                "stream content-type {up}->{cl}: {ct}"
            );

            let raw = resp.text().await.unwrap();
            let (text, prompt, completion, terminal) = extract_stream_usage_and_text(cl, &raw);
            assert_eq!(
                text, "Hello world",
                "stream text mismatch {up}->{cl}: raw={raw}"
            );
            assert_eq!(prompt, 30, "stream prompt tokens {up}->{cl} in raw={raw}");
            assert_eq!(completion, 15, "stream completion tokens {up}->{cl}");
            assert!(terminal, "stream missing terminal event {up}->{cl}: {raw}");
        }
    }
}

#[tokio::test]
async fn tool_calls_roundtrip_across_protocols() {
    let client = gateway_client();
    for up in [
        Protocol::OpenAi,
        Protocol::Responses,
        Protocol::Anthropic,
        Protocol::Gemini,
    ] {
        let gw = start_gateway_with(up, true).await;
        // Send requests containing a tool definition from each inbound protocol.
        for cl in [
            Protocol::OpenAi,
            Protocol::Responses,
            Protocol::Anthropic,
            Protocol::Gemini,
        ] {
            let (url, mut body) = inbound_url_and_body(&gw.base_url, cl, "shared-model", false);
            match cl {
                Protocol::OpenAi => {
                    body["tools"] = json!([{ "type": "function", "function": { "name": "get_weather", "parameters": { "type": "object" } } }]);
                }
                Protocol::Responses => {
                    body["tools"] = json!([{ "type": "function", "name": "get_weather", "parameters": { "type": "object" } }]);
                }
                Protocol::Anthropic => {
                    body["tools"] =
                        json!([{ "name": "get_weather", "input_schema": { "type": "object" } }]);
                }
                Protocol::Gemini => {
                    body["tools"] =
                        json!([{ "functionDeclarations": [{ "name": "get_weather" }] }]);
                }
            }
            // `shared-model` belongs only to the chosen provider in this harness.
            let resp = client.post(&url).json(&body).send().await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "tool status {up}->{cl}");
            let json: Value = resp.json().await.unwrap();
            let ir = decode_response(cl, &json)
                .unwrap_or_else(|e| panic!("tool decode {up}->{cl}: {e} ({json})"));
            assert!(
                !ir.tool_calls.is_empty(),
                "no tool calls in {up}->{cl}: {json}"
            );
            assert!(
                ir.tool_calls
                    .iter()
                    .any(|t| t.name == "get_weather" && t.input["city"] == "Paris"),
                "wrong tool call in {up}->{cl}: {:?}",
                ir.tool_calls
            );
        }
    }
}

#[tokio::test]
async fn gemini_json_array_stream_and_error_shapes() {
    let gw = start_gateway_with(Protocol::OpenAi, false).await;
    let client = gateway_client();

    // Gemini client without alt=sse receives a valid JSON array of candidate chunks.
    let resp = client
        .post(format!(
            "{}/v1beta/models/shared-model:streamGenerateContent",
            gw.base_url
        ))
        .header(header::ACCEPT, "application/json")
        .json(&json!({ "contents": [{ "role": "user", "parts": [{ "text": "hi" }] }] }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let text = resp.text().await.unwrap();
    let arr: Vec<Value> =
        serde_json::from_str(&text).expect("Gemini non-SSE stream must be a valid JSON array");
    assert!(
        arr.len() >= 2,
        "expected chunks in Gemini JSON array: {text}"
    );

    // Anthropic inbound error on invalid JSON returns Anthropic error envelope.
    let resp = client
        .post(format!("{}/v1/messages", gw.base_url))
        .body("{ not json")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let err: Value = resp.json().await.unwrap();
    assert_eq!(err["type"], "error");
    assert!(err["error"]["message"].is_string());
}

#[tokio::test]
async fn truncated_streams_reach_clients_as_protocol_error_events() {
    let upstream = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            let body = concat!(
                "data: {\"id\":\"c\",\"model\":\"upstream-name\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"}}]}\n\n"
            );
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/event-stream")
                .body(Body::from(body))
                .unwrap()
        }),
    );
    let upstream_base = spawn_router(upstream).await;

    let mut provider = provider_for(
        "p-trunc",
        Protocol::OpenAi,
        &format!("{upstream_base}/v1"),
        "key",
    );
    provider.models = vec!["shared-model".to_string()];
    let mut cfg = AppConfig {
        providers: vec![provider],
        ..AppConfig::default()
    };
    cfg.gateway.api_key = Some(TEST_GATEWAY_KEY.to_string());
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("config.json");
    tokio::fs::write(&cfg_path, serde_json::to_vec_pretty(&cfg).unwrap())
        .await
        .unwrap();
    let state = AppState::load(cfg_path, dir.path().join("usage.jsonl"))
        .await
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, agentx_gateway::router(state))
            .await
            .unwrap();
    });
    let gw_base = format!("http://{addr}");
    let client = gateway_client();

    // Same-protocol passthrough: the truncated upstream gets an OpenAI error event + [DONE].
    let (url, body) = inbound_url_and_body(&gw_base, Protocol::OpenAi, "shared-model", true);
    let text = client
        .post(&url)
        .json(&body)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        text.contains("partial"),
        "content should be streamed before the error: {text}"
    );
    assert!(
        text.contains("\"error\""),
        "truncation must surface an error frame: {text}"
    );
    assert!(
        text.contains("[DONE]"),
        "OpenAI stream must still terminate cleanly: {text}"
    );

    // Cross-protocol: Anthropic clients get an Anthropic `event: error` frame.
    let (url, body) = inbound_url_and_body(&gw_base, Protocol::Anthropic, "shared-model", true);
    let text = client
        .post(&url)
        .json(&body)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        text.contains("event: error"),
        "translated truncation must emit Anthropic error event: {text}"
    );
    assert!(
        text.contains("\"type\":\"error\""),
        "translated truncation error shape: {text}"
    );
}
