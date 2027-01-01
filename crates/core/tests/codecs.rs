//! Unit & roundtrip tests for the four protocol codecs (no network involved).

use agentx_core::codec::{
    decode_request, decode_response, encode_request, encode_response, StreamDecoder,
    StreamEncodeOptions, StreamEncoder,
};
use agentx_core::ir::{
    BlockKind, ContentBlock, FinishReason, ImageBlock, ImageSource, Message, ReasoningConfig,
    Request, Response, Role, StreamEvent, ToolCall, ToolSpec, Usage,
};
use agentx_core::Protocol;
use serde_json::{json, Value};

fn all_protocols() -> [Protocol; 4] {
    [
        Protocol::OpenAi,
        Protocol::Responses,
        Protocol::Anthropic,
        Protocol::Gemini,
    ]
}

fn sample_ir_request() -> Request {
    Request {
        model: "upstream-model".into(),
        system: vec!["Be concise.".into()],
        messages: vec![
            Message {
                role: Role::User,
                blocks: vec![ContentBlock::Text("Weather in Paris?".into())],
            },
            Message {
                role: Role::Assistant,
                blocks: vec![ContentBlock::ToolUse {
                    id: "call_1".into(),
                    name: "get_weather".into(),
                    input: json!({"city": "Paris"}),
                }],
            },
            Message {
                role: Role::Tool,
                blocks: vec![ContentBlock::ToolResult {
                    tool_use_id: "call_1".into(),
                    content: "sunny 22C".into(),
                    is_error: false,
                }],
            },
            Message {
                role: Role::User,
                blocks: vec![ContentBlock::Text("Thanks".into())],
            },
        ],
        tools: vec![ToolSpec {
            name: "get_weather".into(),
            description: Some("Get current weather".into()),
            parameters: json!({
                "type": "object",
                "properties": { "city": { "type": "string" } },
                "required": ["city"]
            }),
        }],
        tool_choice: None,
        temperature: Some(0.4),
        top_p: Some(0.9),
        max_tokens: Some(512),
        stop: vec!["END".into()],
        stream: false,
        reasoning: None,
        prompt_cache_key: None,
        prompt_cache_retention: None,
        cache_control_requested: false,
        extra: Default::default(),
    }
}

fn sample_ir_response() -> Response {
    Response {
        id: "sample_1".into(),
        model: "upstream-model".into(),
        text: "It is sunny.".into(),
        thinking: Vec::new(),
        tool_calls: vec![ToolCall {
            id: "call_42".into(),
            name: "get_weather".into(),
            input: json!({"city": "Paris", "unit": "C"}),
        }],
        stop_reason: FinishReason::ToolCalls,
        usage: Usage::new(25, 11, 36),
    }
}

#[test]
fn request_decode_and_encode_all_four_protocols() {
    let ir = sample_ir_request();

    for proto in all_protocols() {
        let body = encode_request(proto, &ir);
        let model_override = if proto == Protocol::Gemini {
            Some("upstream-model")
        } else {
            None
        };
        let decoded = decode_request(proto, &body, model_override)
            .unwrap_or_else(|e| panic!("decode_request failed for {proto}: {e}"));

        assert_eq!(decoded.model, "upstream-model", "{proto} model mismatch");
        assert!(
            !decoded.system.is_empty(),
            "{proto} system prompt lost: {body}"
        );
        assert_eq!(decoded.tools.len(), 1, "{proto} tools lost: {body}");
        assert_eq!(decoded.tools[0].name, "get_weather");
        assert_eq!(
            decoded.tools[0].parameters["properties"]["city"]["type"],
            "string"
        );
        assert_eq!(decoded.temperature, Some(0.4), "{proto} temperature lost");

        // Tool calls and tool results survive.
        let has_tool_use = decoded.messages.iter().any(|m| {
            m.blocks
                .iter()
                .any(|b| matches!(b, ContentBlock::ToolUse { name, .. } if name == "get_weather"))
        });
        let has_tool_result = decoded.messages.iter().any(|m| {
            m.blocks.iter().any(|b| matches!(b, ContentBlock::ToolResult { content, .. } if content.contains("sunny")))
        });
        assert!(has_tool_use, "{proto} ToolUse lost: {body}");
        assert!(has_tool_result, "{proto} ToolResult lost: {body}");
    }
}

#[test]
fn non_stream_response_roundtrip_all_four_protocols() {
    let ir = sample_ir_response();
    for proto in all_protocols() {
        let encoded = encode_response(proto, &ir, "client-model");
        let decoded = decode_response(proto, &encoded)
            .unwrap_or_else(|e| panic!("decode_response failed for {proto}: {e}"));
        assert_eq!(
            decoded.text, "It is sunny.",
            "{proto} text mismatch: {encoded}"
        );
        assert_eq!(
            decoded.tool_calls.len(),
            1,
            "{proto} tool_calls mismatch: {encoded}"
        );
        assert_eq!(decoded.tool_calls[0].name, "get_weather");
        assert_eq!(
            decoded.tool_calls[0].input,
            json!({"city": "Paris", "unit": "C"})
        );
        assert_eq!(decoded.stop_reason, FinishReason::ToolCalls);
        assert_eq!(
            decoded.usage.prompt_tokens, 25,
            "{proto} prompt tokens lost"
        );
        assert_eq!(
            decoded.usage.completion_tokens, 11,
            "{proto} completion tokens lost"
        );
    }
}

/// Simulates realistic upstream SSE `data:` payloads for each protocol.
fn upstream_stream_payloads(proto: Protocol) -> Vec<String> {
    match proto {
        Protocol::OpenAi => vec![
            json!({"id":"c1","model":"m","choices":[{"index":0,"delta":{"role":"assistant"}}]}).to_string(),
            json!({"id":"c1","model":"m","choices":[{"index":0,"delta":{"content":"Hello "}}]}).to_string(),
            json!({"id":"c1","model":"m","choices":[{"index":0,"delta":{"content":"world"}}]}).to_string(),
            json!({"id":"c1","model":"m","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"get_weather","arguments":"{\"city\":"}}]}}]}).to_string(),
            json!({"id":"c1","model":"m","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"Paris\"}"}}]}}]}).to_string(),
            json!({"id":"c1","model":"m","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}).to_string(),
            json!({"id":"c1","model":"m","choices":[],"usage":{"prompt_tokens":30,"completion_tokens":15,"total_tokens":45}}).to_string(),
            "data: [DONE]".to_string(), // handled below; replace plain sentinel
        ],
        Protocol::Anthropic => vec![
            json!({"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","model":"m","content":[],"usage":{"input_tokens":30,"output_tokens":0}}}).to_string(),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}).to_string(),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello "}}).to_string(),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"world"}}).to_string(),
            json!({"type":"content_block_stop","index":0}).to_string(),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_1","name":"get_weather","input":{}}}).to_string(),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"city\":"}}).to_string(),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"\"Paris\"}"}}).to_string(),
            json!({"type":"content_block_stop","index":1}).to_string(),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":15}}).to_string(),
            json!({"type":"message_stop"}).to_string(),
        ],
        Protocol::Gemini => vec![
            json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"Hello "}]}}]}).to_string(),
            json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"world"}]}}]}).to_string(),
            json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"functionCall":{"name":"get_weather","args":{"city":"Paris"}}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":30,"candidatesTokenCount":15,"totalTokenCount":45}}).to_string(),
        ],
        Protocol::Responses => vec![
            json!({"type":"response.created","response":{"id":"resp_1","object":"response","status":"in_progress","model":"m","output":[]}}).to_string(),
            json!({"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":"msg_1","role":"assistant","content":[]}}).to_string(),
            json!({"type":"response.output_text.delta","item_id":"msg_1","output_index":0,"content_index":0,"delta":"Hello "}).to_string(),
            json!({"type":"response.output_text.delta","item_id":"msg_1","output_index":0,"content_index":0,"delta":"world"}).to_string(),
            json!({"type":"response.output_item.done","output_index":0,"item":{"type":"message","id":"msg_1","role":"assistant","content":[{"type":"output_text","text":"Hello world"}]}}).to_string(),
            json!({"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","id":"fc_1","call_id":"call_r1","name":"get_weather","arguments":""}}).to_string(),
            json!({"type":"response.function_call_arguments.delta","item_id":"fc_1","output_index":1,"delta":"{\"city\":"}).to_string(),
            json!({"type":"response.function_call_arguments.delta","item_id":"fc_1","output_index":1,"delta":"\"Paris\"}"}).to_string(),
            json!({"type":"response.output_item.done","output_index":1,"item":{"type":"function_call","id":"fc_1","call_id":"call_r1","name":"get_weather","arguments":"{\"city\":\"Paris\"}"}}).to_string(),
            json!({"type":"response.completed","response":{"id":"resp_1","object":"response","status":"completed","model":"m","output":[],"usage":{"input_tokens":30,"output_tokens":15,"total_tokens":45}}}).to_string(),
        ],
    }
}

/// Feeds raw upstream payloads through StreamDecoder -> StreamEncoder -> StreamDecoder
/// and reconstructs assistant text, tool calls and usage.
fn roundtrip_stream(
    upstream: Protocol,
    client: Protocol,
) -> (String, Vec<(String, String)>, Usage, Option<FinishReason>) {
    let mut up_dec = StreamDecoder::for_protocol(upstream);
    let mut cl_enc = StreamEncoder::for_protocol(
        client,
        StreamEncodeOptions {
            model: "client-model".into(),
        },
    );
    let mut wire_frames: Vec<String> = Vec::new();

    let mut payloads = upstream_stream_payloads(upstream);
    if upstream == Protocol::OpenAi {
        // Replace sentinel with proper `[DONE]` payload.
        if let Some(last) = payloads.last_mut() {
            *last = "[DONE]".to_string();
        }
    }

    for p in payloads {
        let events = up_dec.push_data(&p);
        for ev in events {
            wire_frames.extend(cl_enc.push(&ev));
        }
    }
    let tail = up_dec.finish();
    for ev in tail {
        wire_frames.extend(cl_enc.push(&ev));
    }
    wire_frames.extend(cl_enc.finish());

    // Now decode client-facing wire frames back into IR using client's decoder.
    let mut cl_dec = StreamDecoder::for_protocol(client);
    let mut all_events: Vec<StreamEvent> = Vec::new();
    for frame in &wire_frames {
        for line in frame.lines() {
            if let Some(rest) = line.strip_prefix("data:") {
                let data = rest.trim();
                if !data.is_empty() {
                    all_events.extend(cl_dec.push_data(data));
                }
            }
        }
    }
    all_events.extend(cl_dec.finish());

    // Accumulate tool call arguments per block index.
    let mut text = String::new();
    let mut tools: Vec<(usize, String, String, String)> = Vec::new();
    let mut usage = Usage::default();
    let mut finish = None;

    for ev in all_events {
        match ev {
            StreamEvent::TextDelta { text: t, .. } => text.push_str(&t),
            StreamEvent::BlockStart {
                index,
                kind: BlockKind::ToolUse { name, .. },
            } => {
                if let Some(entry) = tools.iter_mut().find(|t| t.0 == index) {
                    entry.2 = name;
                } else {
                    tools.push((index, String::new(), name, String::new()));
                }
            }
            StreamEvent::ToolArgsDelta { index, json } => {
                if let Some(entry) = tools.iter_mut().find(|t| t.0 == index) {
                    entry.3.push_str(&json);
                } else {
                    tools.push((index, String::new(), String::new(), json));
                }
            }
            StreamEvent::MessageDelta {
                stop_reason,
                usage: u,
            } => {
                if let Some(r) = stop_reason {
                    finish = Some(r);
                }
                if let Some(u) = u {
                    if u.prompt_tokens > 0 {
                        usage.prompt_tokens = u.prompt_tokens;
                    }
                    if u.completion_tokens > 0 {
                        usage.completion_tokens = u.completion_tokens;
                    }
                    usage.total_tokens = u
                        .total_tokens
                        .max(usage.prompt_tokens + usage.completion_tokens);
                }
            }
            _ => {}
        }
    }

    tools.sort_by_key(|t| t.0);
    let tool_pairs = tools
        .into_iter()
        .map(|(_, _, name, args)| {
            let v: Value = serde_json::from_str(&args).unwrap_or_else(|_| json!({"_raw": args}));
            (name, v.to_string())
        })
        .collect();

    (text, tool_pairs, usage, finish)
}

#[test]
fn cross_protocol_stream_roundtrip_matrix_4x4() {
    for up in all_protocols() {
        for cl in all_protocols() {
            let (text, tools, usage, finish) = roundtrip_stream(up, cl);
            assert_eq!(text, "Hello world", "stream text mismatch {up} -> {cl}");

            let get_weather: Vec<&(String, String)> = tools
                .iter()
                .filter(|(name, _)| name == "get_weather")
                .collect();
            assert_eq!(
                get_weather.len(),
                1,
                "expected 1 get_weather tool call in {up} -> {cl}, got tools: {tools:?}"
            );
            let parsed_args: Value = serde_json::from_str(&get_weather[0].1).unwrap();
            assert_eq!(
                parsed_args["city"], "Paris",
                "tool args mismatch {up} -> {cl}"
            );

            assert_eq!(
                usage.prompt_tokens, 30,
                "prompt tokens lost in {up} -> {cl}"
            );
            assert_eq!(
                usage.completion_tokens, 15,
                "completion tokens lost in {up} -> {cl}"
            );
            assert!(finish.is_some(), "missing finish reason in {up} -> {cl}");
        }
    }
}

#[test]
fn anthropic_request_requires_max_tokens_default_and_merges_roles() {
    let ir = sample_ir_request();
    let encoded = encode_request(Protocol::Anthropic, &ir);
    assert_eq!(encoded["max_tokens"], 512);
    let mut ir_no_max = ir.clone();
    ir_no_max.max_tokens = None;
    let encoded_default = encode_request(Protocol::Anthropic, &ir_no_max);
    assert_eq!(encoded_default["max_tokens"], 4096);
    assert!(encoded.get("system").is_some());
    assert!(encoded.get("tools").unwrap()[0]
        .get("input_schema")
        .is_some());

    let msgs = encoded["messages"].as_array().unwrap();
    // Consecutive user/tool messages merge into alternating roles.
    for pair in msgs.windows(2) {
        assert_ne!(
            pair[0]["role"], pair[1]["role"],
            "adjacent same-role messages not merged: {msgs:?}"
        );
    }
}

#[test]
fn gemini_encode_omits_body_model_and_pairs_tool_names() {
    let ir = sample_ir_request();
    let encoded = encode_request(Protocol::Gemini, &ir);
    assert!(
        encoded.get("model").is_none(),
        "Gemini body must not include `model` field"
    );
    assert!(encoded["tools"][0]["functionDeclarations"].is_array());
}

#[test]
fn image_blocks_roundtrip_all_four_protocols() {
    let mut req = sample_ir_request();
    req.messages = vec![Message {
        role: Role::User,
        blocks: vec![
            ContentBlock::Text("Describe these images.".into()),
            ContentBlock::Image(
                ImageBlock::from_data_uri("data:image/png;base64,AAAA", Some("high".into()))
                    .unwrap(),
            ),
            ContentBlock::Image(ImageBlock::from_url("https://example.com/cat.jpg", None)),
        ],
    }];
    req.tools.clear();

    for proto in all_protocols() {
        let body = encode_request(proto, &req);
        let override_model = (proto == Protocol::Gemini).then_some("upstream-model");
        let decoded = decode_request(proto, &body, override_model)
            .unwrap_or_else(|e| panic!("image decode failed for {proto}: {e} ({body})"));
        let images: Vec<&ImageBlock> = decoded
            .messages
            .iter()
            .flat_map(|m| m.blocks.iter())
            .filter_map(|b| match b {
                ContentBlock::Image(image) => Some(image),
                _ => None,
            })
            .collect();
        assert_eq!(images.len(), 2, "{proto} image count lost: {body}");
        assert!(
            matches!(
                &images[0].source,
                ImageSource::Base64 { media_type, data }
                    if media_type == "image/png" && data == "AAAA"
            ),
            "{proto} base64 image mismatch: {body}"
        );
        if matches!(proto, Protocol::OpenAi | Protocol::Responses) {
            assert_eq!(images[0].detail.as_deref(), Some("high"), "{proto}");
        }
        assert!(
            matches!(
                &images[1].source,
                ImageSource::Url { url, .. } if url == "https://example.com/cat.jpg"
            ),
            "{proto} url image mismatch: {body}"
        );
        assert!(
            decoded.messages[0].blocks.iter().any(|b| matches!(
                b,
                ContentBlock::Text(t) if t.contains("Describe these images.")
            )),
            "{proto} text near images lost: {body}"
        );
    }

    // Wire shapes follow each protocol's native image block.
    let openai = encode_request(Protocol::OpenAi, &req);
    assert_eq!(openai["messages"][1]["content"][1]["type"], "image_url");
    assert!(openai["messages"][1]["content"][1]["image_url"]["url"]
        .as_str()
        .unwrap()
        .starts_with("data:image/png;base64,"));
    let responses = encode_request(Protocol::Responses, &req);
    assert_eq!(responses["input"][0]["content"][1]["type"], "input_image");
    assert_eq!(
        responses["input"][0]["content"][2]["image_url"],
        "https://example.com/cat.jpg"
    );
    let anthropic = encode_request(Protocol::Anthropic, &req);
    assert_eq!(
        anthropic["messages"][0]["content"][1]["source"]["type"],
        "base64"
    );
    assert_eq!(
        anthropic["messages"][0]["content"][2]["source"]["type"],
        "url"
    );
    let gemini = encode_request(Protocol::Gemini, &req);
    assert_eq!(
        gemini["contents"][0]["parts"][1]["inlineData"]["mimeType"],
        "image/png"
    );
    assert_eq!(
        gemini["contents"][0]["parts"][2]["fileData"]["fileUri"],
        "https://example.com/cat.jpg"
    );
}

#[test]
fn reasoning_settings_map_across_protocols() {
    let mut req = sample_ir_request();
    req.max_tokens = Some(1024);
    req.reasoning = Some(ReasoningConfig {
        effort: Some("high".into()),
        ..Default::default()
    });

    let openai = encode_request(Protocol::OpenAi, &req);
    assert_eq!(openai["reasoning_effort"], "high");
    let responses = encode_request(Protocol::Responses, &req);
    assert_eq!(responses["reasoning"]["effort"], "high");
    let anthropic = encode_request(Protocol::Anthropic, &req);
    assert_eq!(anthropic["thinking"]["type"], "enabled");
    assert_eq!(anthropic["thinking"]["budget_tokens"], 8192);
    assert!(anthropic["max_tokens"].as_u64().unwrap() > 8192);
    assert!(
        anthropic.get("temperature").is_none() && anthropic.get("top_p").is_none(),
        "extended thinking must not forward incompatible sampling params"
    );
    let gemini = encode_request(Protocol::Gemini, &req);
    assert_eq!(
        gemini["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        8192
    );

    // Anthropic budget-only request maps to effort-based providers.
    let anthropic_body = json!({
        "model": "m",
        "max_tokens": 4096,
        "messages": [{ "role": "user", "content": "hi" }],
        "thinking": { "type": "enabled", "budget_tokens": 2048 }
    });
    let decoded = decode_request(Protocol::Anthropic, &anthropic_body, None).unwrap();
    assert_eq!(
        decoded.reasoning.as_ref().unwrap().budget_tokens,
        Some(2048)
    );
    let openai = encode_request(Protocol::OpenAi, &decoded);
    assert_eq!(openai["reasoning_effort"], "medium");
    let gemini = encode_request(Protocol::Gemini, &decoded);
    assert_eq!(
        gemini["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        2048
    );
}

#[test]
fn prompt_cache_hints_map_between_protocols() {
    let body = json!({
        "model": "m",
        "input": "hi",
        "reasoning": { "effort": "low", "summary": "concise" },
        "prompt_cache_key": "conv-1",
        "prompt_cache_retention": "24h"
    });
    let decoded = decode_request(Protocol::Responses, &body, None).unwrap();
    assert_eq!(decoded.prompt_cache_key.as_deref(), Some("conv-1"));
    assert_eq!(decoded.prompt_cache_retention.as_deref(), Some("24h"));
    let reasoning = decoded.reasoning.as_ref().unwrap();
    assert_eq!(reasoning.effort.as_deref(), Some("low"));
    assert_eq!(reasoning.summary.as_deref(), Some("concise"));

    let openai = encode_request(Protocol::OpenAi, &decoded);
    assert_eq!(openai["prompt_cache_key"], "conv-1");
    assert_eq!(openai["prompt_cache_retention"], "24h");
    assert_eq!(openai["reasoning_effort"], "low");

    let anthropic = encode_request(Protocol::Anthropic, &decoded);
    assert_eq!(anthropic["thinking"]["budget_tokens"], 1024);
    let last_block = anthropic["messages"][0]["content"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(last_block["cache_control"]["type"], "ephemeral");

    let gemini = encode_request(Protocol::Gemini, &decoded);
    let thinking = &gemini["generationConfig"]["thinkingConfig"];
    assert_eq!(thinking["thinkingBudget"], 1024);
    assert_eq!(thinking["includeThoughts"], true);

    let anthropic_body = json!({
        "model": "m",
        "max_tokens": 128,
        "system": [{ "type": "text", "text": "sys", "cache_control": { "type": "ephemeral" } }],
        "messages": [{ "role": "user", "content": "hi" }]
    });
    let decoded = decode_request(Protocol::Anthropic, &anthropic_body, None).unwrap();
    assert!(decoded.cache_control_requested);
}

#[test]
fn responses_stream_decoder_maps_reasoning_summary_deltas() {
    let mut decoder = StreamDecoder::for_protocol(Protocol::Responses);
    let events = decoder.push_data(
        &json!({
            "type": "response.reasoning_summary_text.delta",
            "item_id": "rs_1",
            "output_index": 0,
            "delta": "thinking step"
        })
        .to_string(),
    );
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ThinkingDelta { text, .. } if text == "thinking step"
    )));
}

#[test]
fn cache_tokens_are_normalized_when_decoding_all_protocols() {
    let openai = json!({
        "id": "c",
        "model": "m",
        "choices": [{ "index": 0, "message": { "role": "assistant", "content": "hi" }, "finish_reason": "stop" }],
        "usage": {
            "prompt_tokens": 100,
            "completion_tokens": 10,
            "total_tokens": 110,
            "prompt_tokens_details": { "cached_tokens": 60 }
        }
    });
    let decoded = decode_response(Protocol::OpenAi, &openai).unwrap();
    assert_eq!(decoded.usage, Usage::new(100, 10, 110).with_cache(60, 0));

    let responses = json!({
        "id": "r",
        "object": "response",
        "status": "completed",
        "model": "m",
        "output": [{
            "type": "message",
            "role": "assistant",
            "content": [{ "type": "output_text", "text": "hi" }]
        }],
        "usage": {
            "input_tokens": 100,
            "output_tokens": 10,
            "total_tokens": 110,
            "input_tokens_details": { "cached_tokens": 60 }
        }
    });
    let decoded = decode_response(Protocol::Responses, &responses).unwrap();
    assert_eq!(decoded.usage, Usage::new(100, 10, 110).with_cache(60, 0));

    let anthropic = json!({
        "id": "msg",
        "type": "message",
        "role": "assistant",
        "model": "m",
        "content": [{ "type": "text", "text": "hi" }],
        "stop_reason": "end_turn",
        "usage": {
            "input_tokens": 40,
            "output_tokens": 10,
            "cache_read_input_tokens": 50,
            "cache_creation_input_tokens": 10
        }
    });
    let decoded = decode_response(Protocol::Anthropic, &anthropic).unwrap();
    assert_eq!(
        decoded.usage.prompt_tokens, 100,
        "Anthropic total input must include cache read/write"
    );
    assert_eq!(decoded.usage.completion_tokens, 10);
    assert_eq!(decoded.usage.cache_read_tokens, 50);
    assert_eq!(decoded.usage.cache_write_tokens, 10);
    assert_eq!(decoded.usage.total_tokens, 110);

    let gemini = json!({
        "candidates": [{
            "content": { "role": "model", "parts": [{ "text": "hi" }] },
            "finishReason": "STOP"
        }],
        "usageMetadata": {
            "promptTokenCount": 100,
            "candidatesTokenCount": 10,
            "totalTokenCount": 110,
            "cachedContentTokenCount": 60
        }
    });
    let decoded = decode_response(Protocol::Gemini, &gemini).unwrap();
    assert_eq!(decoded.usage, Usage::new(100, 10, 110).with_cache(60, 0));
}

#[test]
fn cache_tokens_are_preserved_when_encoding_responses() {
    let mut ir = sample_ir_response();
    ir.usage = Usage::new(100, 10, 110).with_cache(60, 20);

    let openai = encode_response(Protocol::OpenAi, &ir, "m");
    assert_eq!(openai["usage"]["prompt_tokens"], 100);
    assert_eq!(
        openai["usage"]["prompt_tokens_details"]["cached_tokens"],
        60
    );

    let responses = encode_response(Protocol::Responses, &ir, "m");
    assert_eq!(responses["usage"]["input_tokens"], 100);
    assert_eq!(
        responses["usage"]["input_tokens_details"]["cached_tokens"],
        60
    );

    let anthropic = encode_response(Protocol::Anthropic, &ir, "m");
    assert_eq!(anthropic["usage"]["input_tokens"], 20);
    assert_eq!(anthropic["usage"]["cache_read_input_tokens"], 60);
    assert_eq!(anthropic["usage"]["cache_creation_input_tokens"], 20);
    assert_eq!(anthropic["usage"]["output_tokens"], 10);

    let gemini = encode_response(Protocol::Gemini, &ir, "m");
    assert_eq!(gemini["usageMetadata"]["promptTokenCount"], 100);
    assert_eq!(gemini["usageMetadata"]["cachedContentTokenCount"], 60);
}

#[test]
fn anthropic_stream_decoder_keeps_cache_tokens_from_message_start() {
    let mut decoder = StreamDecoder::for_protocol(Protocol::Anthropic);
    let start = json!({
        "type": "message_start",
        "message": {
            "id": "msg",
            "type": "message",
            "role": "assistant",
            "model": "m",
            "content": [],
            "usage": {
                "input_tokens": 40,
                "output_tokens": 1,
                "cache_read_input_tokens": 50,
                "cache_creation_input_tokens": 10
            }
        }
    });
    let _ = decoder.push_data(&start.to_string());
    let delta = json!({
        "type": "message_delta",
        "delta": { "stop_reason": "end_turn" },
        "usage": { "output_tokens": 10 }
    });
    let events = decoder.push_data(&delta.to_string());

    let usage = events
        .into_iter()
        .find_map(|event| match event {
            StreamEvent::MessageDelta {
                usage: Some(usage), ..
            } => Some(usage),
            _ => None,
        })
        .expect("message_delta should carry final usage");
    assert_eq!(usage.prompt_tokens, 100);
    assert_eq!(usage.completion_tokens, 10);
    assert_eq!(usage.cache_read_tokens, 50);
    assert_eq!(usage.cache_write_tokens, 10);
    assert_eq!(usage.total_tokens, 110);
}

#[test]
fn gemini_normalizes_tool_schemas_and_specific_tool_choice() {
    let mut request = sample_ir_request();
    request.tools = vec![ToolSpec {
        name: "lookup".into(),
        description: Some("Look up a record".into()),
        parameters: json!({
            "$defs": {
                "Item": {
                    "type": "object",
                    "properties": { "name": { "type": "string" } },
                    "required": ["name"]
                }
            },
            "type": "object",
            "properties": {
                "item": { "$ref": "#/$defs/Item" },
                "mode": { "enum": ["auto", "manual"] },
                "meta": { "oneOf": [{ "type": "string" }, { "type": "integer" }] },
                "secret": { "type": "string", "x-mcp-header": true }
            },
            "required": ["item", "missing"],
            "additionalProperties": false,
            "x-extra": true
        }),
    }];
    request.tool_choice = Some(json!({
        "type": "function",
        "function": { "name": "lookup" }
    }));

    let body = encode_request(Protocol::Gemini, &request);
    let params = &body["tools"][0]["functionDeclarations"][0]["parameters"];
    assert_eq!(params["type"], "object");
    assert_eq!(params["additionalProperties"], Value::Null);
    assert_eq!(params["x-extra"], Value::Null);
    assert_eq!(params["properties"]["item"]["type"], "object");
    assert_eq!(
        params["properties"]["item"]["properties"]["name"]["type"],
        "string"
    );
    assert_eq!(params["properties"]["item"]["required"], json!(["name"]));
    assert_eq!(params["properties"]["mode"]["type"], "string");
    assert_eq!(
        params["properties"]["meta"]["anyOf"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(params["properties"]["secret"].get("x-mcp-header").is_none());
    assert_eq!(params["required"], json!(["item"]));
    assert_eq!(
        body["toolConfig"]["functionCallingConfig"],
        json!({ "mode": "ANY", "allowedFunctionNames": ["lookup"] })
    );

    let decoded = decode_request(
        Protocol::Gemini,
        &json!({
            "contents": [{ "role": "user", "parts": [{ "text": "hi" }] }],
            "tools": [{
                "functionDeclarations": [{
                    "name": "lookup",
                    "parametersJsonSchema": {
                        "type": "object",
                        "properties": { "query": { "type": "string" } }
                    }
                }]
            }],
            "toolConfig": {
                "functionCallingConfig": {
                    "mode": "ANY",
                    "allowedFunctionNames": ["lookup"]
                }
            }
        }),
        Some("gemini-test"),
    )
    .unwrap();
    assert_eq!(
        decoded.tools[0].parameters["properties"]["query"]["type"],
        "string"
    );
    assert_eq!(
        decoded.tool_choice.as_ref().unwrap()["function"]["name"],
        "lookup"
    );
}

#[test]
fn gemini_usage_counts_thought_tokens_and_response_model_version_uses_request_model() {
    let decoded = decode_response(
        Protocol::Gemini,
        &json!({
            "candidates": [{
                "content": { "role": "model", "parts": [{ "text": "answer" }] },
                "finishReason": "STOP"
            }],
            "usageMetadata": {
                "promptTokenCount": 10,
                "candidatesTokenCount": 5,
                "thoughtsTokenCount": 7,
                "totalTokenCount": 22
            }
        }),
    )
    .unwrap();
    assert_eq!(decoded.usage.completion_tokens, 12);
    assert_eq!(decoded.usage.total_tokens, 22);

    let response = sample_ir_response();
    let encoded = encode_response(Protocol::Gemini, &response, "requested-model");
    assert_eq!(encoded["modelVersion"], "requested-model");
}

#[test]
fn responses_stream_encoder_emits_reasoning_summary_deltas() {
    let mut encoder = StreamEncoder::for_protocol(
        Protocol::Responses,
        StreamEncodeOptions { model: "m".into() },
    );
    let mut frames = encoder.push(&StreamEvent::ThinkingDelta {
        index: 0,
        text: "think".into(),
    });
    frames.extend(encoder.push(&StreamEvent::BlockStop { index: 0 }));
    let joined = frames.join("");
    assert!(joined.contains("response.reasoning_summary_text.delta"));
    assert!(joined.contains("think"));
    assert!(joined.contains("\"type\":\"reasoning\""));
}

#[test]
fn anthropic_and_openai_finish_and_thinking_edge_cases() {
    let mut response = sample_ir_response();
    response.thinking = vec!["plan".into()];
    let anthropic = encode_response(Protocol::Anthropic, &response, "m");
    assert_eq!(anthropic["content"][0]["type"], "thinking");
    assert!(anthropic["content"][0].get("signature").is_some());

    let openai = decode_response(
        Protocol::OpenAi,
        &json!({
            "id": "chatcmpl-x",
            "object": "chat.completion",
            "created": 0,
            "model": "m",
            "choices": [{
                "index": 0,
                "message": { "role": "assistant", "content": "", "reasoning": "because" },
                "finish_reason": "content-filter"
            }]
        }),
    )
    .unwrap();
    assert_eq!(openai.stop_reason, FinishReason::ContentFilter);
    assert_eq!(openai.thinking, vec!["because".to_string()]);
}

#[test]
fn gemini_request_preserves_thought_signature() {
    let decoded = decode_request(
        Protocol::Gemini,
        &json!({
            "contents": [{
                "role": "model",
                "parts": [{ "text": "hidden plan", "thought": true, "thoughtSignature": "sig-1" }]
            }]
        }),
        Some("gemini-test"),
    )
    .unwrap();
    assert!(matches!(
        &decoded.messages[0].blocks[0],
        ContentBlock::Thinking { text, signature }
            if text == "hidden plan" && signature.as_deref() == Some("sig-1")
    ));

    let encoded = encode_request(Protocol::Gemini, &decoded);
    assert_eq!(
        encoded["contents"][0]["parts"][0]["thoughtSignature"],
        "sig-1"
    );
    assert_eq!(encoded["contents"][0]["parts"][0]["thought"], true);
}
