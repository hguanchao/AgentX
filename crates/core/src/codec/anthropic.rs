//! Anthropic Messages (`/v1/messages`) wire codec.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::{merge_usage, sse_frame, CodecError, StreamEncodeOptions};
use crate::ir::{
    normalize_effort, plain_text_of, BlockKind, ContentBlock, FinishReason, ImageBlock,
    ImageSource, Message, ReasoningConfig, Request, Response, Role, StreamEvent, ToolCall,
    ToolSpec, Usage,
};

const DEFAULT_MAX_TOKENS: u64 = 4096;

pub fn decode_request(body: &Value) -> Result<Request, CodecError> {
    let obj = body
        .as_object()
        .ok_or_else(|| CodecError::msg("Anthropic request body must be an object"))?;
    let model = obj
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| CodecError::msg("`model` is required"))?
        .to_string();

    let mut system = Vec::new();
    if let Some(s) = obj.get("system") {
        match s {
            Value::String(text) if !text.is_empty() => system.push(text.clone()),
            Value::Array(blocks) => {
                for b in blocks {
                    if let Some(t) = b.get("text").and_then(Value::as_str) {
                        if !t.is_empty() {
                            system.push(t.to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut messages: Vec<Message> = Vec::new();
    if let Some(arr) = obj.get("messages").and_then(Value::as_array) {
        for m in arr {
            let role = match m.get("role").and_then(Value::as_str) {
                Some("assistant") => Role::Assistant,
                _ => Role::User,
            };
            let blocks = decode_anthropic_blocks(m.get("content").unwrap_or(&Value::Null));
            if !blocks.is_empty() {
                messages.push(Message { role, blocks });
            }
        }
    }

    let mut tools = Vec::new();
    if let Some(arr) = obj.get("tools").and_then(Value::as_array) {
        for t in arr {
            let Some(name) = t.get("name").and_then(Value::as_str) else {
                continue;
            };
            // Skip Anthropic built-in server tools (e.g. web_search_20250305) unless user-defined.
            if t.get("type")
                .and_then(Value::as_str)
                .map(|s| s != "custom")
                .unwrap_or(false)
                && t.get("input_schema").is_none()
            {
                continue;
            }
            tools.push(ToolSpec {
                name: name.to_string(),
                description: t
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                parameters: t
                    .get("input_schema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object"})),
            });
        }
    }

    let stop = obj
        .get("stop_sequences")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let mut reasoning = ReasoningConfig::default();
    if let Some(thinking) = obj.get("thinking") {
        match thinking.get("type").and_then(Value::as_str) {
            Some("enabled") => {
                reasoning.budget_tokens = thinking.get("budget_tokens").and_then(Value::as_u64);
            }
            Some("disabled") => {
                reasoning.effort = Some("none".to_string());
            }
            Some("adaptive") => {
                if let Some(effort) = obj
                    .get("output_config")
                    .and_then(|v| v.get("effort"))
                    .and_then(Value::as_str)
                {
                    reasoning.effort =
                        Some(normalize_effort(effort).unwrap_or_else(|| effort.to_string()));
                } else {
                    reasoning.include_thoughts = Some(true);
                }
            }
            _ => {}
        }
    }
    if reasoning.effort.is_none() {
        if let Some(effort) = obj
            .get("output_config")
            .and_then(|v| v.get("effort"))
            .and_then(Value::as_str)
        {
            reasoning.effort = Some(normalize_effort(effort).unwrap_or_else(|| effort.to_string()));
        }
    }
    let reasoning = (!reasoning.is_empty()).then_some(reasoning);

    Ok(Request {
        model,
        system,
        messages,
        tools,
        tool_choice: obj.get("tool_choice").cloned(),
        temperature: obj.get("temperature").and_then(Value::as_f64),
        top_p: obj.get("top_p").and_then(Value::as_f64),
        max_tokens: obj.get("max_tokens").and_then(Value::as_u64),
        stop,
        stream: obj.get("stream").and_then(Value::as_bool).unwrap_or(false),
        reasoning,
        prompt_cache_key: None,
        prompt_cache_retention: None,
        cache_control_requested: contains_cache_control(body),
        extra: Default::default(),
    })
}

fn contains_cache_control(value: &Value) -> bool {
    match value {
        Value::Object(map) => {
            map.contains_key("cache_control") || map.values().any(contains_cache_control)
        }
        Value::Array(items) => items.iter().any(contains_cache_control),
        _ => false,
    }
}

fn decode_anthropic_blocks(content: &Value) -> Vec<ContentBlock> {
    let mut blocks = Vec::new();
    match content {
        Value::String(s) => {
            if !s.is_empty() {
                blocks.push(ContentBlock::Text(s.clone()));
            }
        }
        Value::Array(arr) => {
            for b in arr {
                match b.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = b.get("text").and_then(Value::as_str) {
                            if !t.is_empty() {
                                blocks.push(ContentBlock::Text(t.to_string()));
                            }
                        }
                    }
                    Some("image") => {
                        if let Some(src) = b.get("source") {
                            let cache_control = b.get("cache_control").cloned();
                            let image = match src.get("type").and_then(Value::as_str) {
                                Some("base64") | None => {
                                    match (
                                        src.get("media_type").and_then(Value::as_str),
                                        src.get("data").and_then(Value::as_str),
                                    ) {
                                        (Some(mt), Some(data)) => Some(ImageBlock {
                                            source: ImageSource::Base64 {
                                                media_type: mt.to_string(),
                                                data: data.to_string(),
                                            },
                                            detail: None,
                                            cache_control,
                                        }),
                                        _ => None,
                                    }
                                }
                                Some("url") => src
                                    .get("url")
                                    .and_then(Value::as_str)
                                    .filter(|u| !u.is_empty())
                                    .map(|url| ImageBlock {
                                        source: ImageSource::Url {
                                            url: url.to_string(),
                                            media_type: None,
                                        },
                                        detail: None,
                                        cache_control,
                                    }),
                                _ => None,
                            };
                            if let Some(image) = image {
                                blocks.push(ContentBlock::Image(image));
                            }
                        }
                    }
                    Some("tool_use") => {
                        let name = b
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let id = b
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let input = b.get("input").cloned().unwrap_or_else(|| json!({}));
                        blocks.push(ContentBlock::ToolUse { id, name, input });
                    }
                    Some("tool_result") => {
                        let id = b
                            .get("tool_use_id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let content = plain_text_of(
                            b.get("content").unwrap_or(&Value::String(String::new())),
                        );
                        let is_error = b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                        blocks.push(ContentBlock::ToolResult {
                            tool_use_id: id,
                            content,
                            is_error,
                        });
                    }
                    Some("thinking") => {
                        let text = b
                            .get("thinking")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let signature = b
                            .get("signature")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        if !text.is_empty() {
                            blocks.push(ContentBlock::Thinking { text, signature });
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    blocks
}

pub fn encode_request(req: &Request) -> Value {
    let mut system_text = req.system.clone();
    let mut grouped: Vec<(&'static str, Vec<Value>)> = Vec::new();

    for m in &req.messages {
        let target_role: &'static str = match m.role {
            Role::System | Role::Developer => {
                let t: String = m
                    .blocks
                    .iter()
                    .filter_map(|b| match b {
                        ContentBlock::Text(s) => Some(s.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                if !t.is_empty() {
                    system_text.push(t);
                }
                continue;
            }
            Role::User | Role::Tool => "user",
            Role::Assistant => "assistant",
        };

        let mut blocks: Vec<Value> = Vec::new();
        for b in &m.blocks {
            match b {
                ContentBlock::Text(t) if !t.is_empty() => {
                    blocks.push(json!({ "type": "text", "text": t }));
                }
                ContentBlock::Image(image) => {
                    let source = match &image.source {
                        ImageSource::Base64 { media_type, data } => json!({
                            "type": "base64",
                            "media_type": media_type,
                            "data": data,
                        }),
                        ImageSource::Url { url, .. } => json!({
                            "type": "url",
                            "url": url,
                        }),
                    };
                    let mut block = json!({ "type": "image", "source": source });
                    if let Some(cache_control) = &image.cache_control {
                        block["cache_control"] = cache_control.clone();
                    }
                    blocks.push(block);
                }
                ContentBlock::ToolUse { id, name, input } => {
                    blocks.push(json!({
                        "type": "tool_use",
                        "id": id,
                        "name": name,
                        "input": input,
                    }));
                }
                ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    is_error,
                } => {
                    let mut item = json!({
                        "type": "tool_result",
                        "tool_use_id": tool_use_id,
                        "content": content,
                    });
                    if *is_error {
                        item["is_error"] = Value::Bool(true);
                    }
                    blocks.push(item);
                }
                ContentBlock::Thinking { text, signature } => {
                    // Anthropic requires a valid signature on historical thinking blocks.
                    if let Some(sig) = signature.as_deref().filter(|s| !s.is_empty()) {
                        blocks.push(json!({
                            "type": "thinking",
                            "thinking": text,
                            "signature": sig,
                        }));
                    }
                }
                _ => {}
            }
        }

        if blocks.is_empty() {
            continue;
        }

        // Anthropic requires strictly alternating user/assistant roles; merge runs.
        if let Some((last_role, last_blocks)) = grouped.last_mut() {
            if *last_role == target_role {
                last_blocks.extend(blocks);
                continue;
            }
        }
        grouped.push((target_role, blocks));
    }

    let mut messages: Vec<Value> = grouped
        .into_iter()
        .map(|(role, blocks)| json!({ "role": role, "content": blocks }))
        .collect();

    // Anthropic-style prompt cache control mapping: when the caller asked for
    // caching through an OpenAI-compatible key, place breakpoints on the system
    // prompt and the final message block.
    if req.prompt_cache_key.is_some() {
        if let Some(last_message) = messages.last_mut() {
            if let Some(blocks) = last_message
                .get_mut("content")
                .and_then(Value::as_array_mut)
            {
                if let Some(block) = blocks.iter_mut().rev().find(|b| {
                    matches!(
                        b.get("type").and_then(Value::as_str),
                        Some("text" | "image" | "tool_result")
                    )
                }) {
                    if let Some(obj) = block.as_object_mut() {
                        obj.insert("cache_control".to_string(), json!({ "type": "ephemeral" }));
                    }
                }
            }
        }
    }

    let mut max_tokens = req.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS).max(1);
    let mut thinking: Option<Value> = None;
    if let Some(reasoning) = &req.reasoning {
        let effort = reasoning.effective_effort();
        let disabled = matches!(effort.as_deref(), Some("none" | "off" | "disabled"))
            || reasoning.budget_tokens == Some(0);
        if !disabled {
            if let Some(budget) = reasoning.effective_budget().filter(|b| *b > 0) {
                let budget = budget.max(1024);
                max_tokens = max_tokens.max(budget + 1024);
                thinking = Some(json!({ "type": "enabled", "budget_tokens": budget }));
            } else if reasoning.include_thoughts == Some(true) {
                thinking = Some(json!({ "type": "adaptive" }));
            }
        }
    }

    let thinking_enabled = thinking.is_some();
    let mut obj = json!({
        "model": req.model,
        "max_tokens": max_tokens,
        "messages": messages,
        "stream": req.stream,
    });

    if let Some(thinking) = thinking {
        obj["thinking"] = thinking;
    }

    let joined_system = system_text.join("\n\n");
    if !joined_system.is_empty() {
        if req.prompt_cache_key.is_some() {
            obj["system"] = json!([{
                "type": "text",
                "text": joined_system,
                "cache_control": { "type": "ephemeral" },
            }]);
        } else {
            obj["system"] = Value::String(joined_system);
        }
    }
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                let mut item = json!({
                    "name": t.name,
                    "input_schema": if t.parameters.is_null() { json!({"type":"object"}) } else { t.parameters.clone() },
                });
                if let Some(d) = &t.description {
                    item["description"] = Value::String(d.clone());
                }
                item
            })
            .collect();
        obj["tools"] = Value::Array(tools);
    }
    if let Some(choice) = &req.tool_choice {
        if let Some(mapped) = tool_choice_to_anthropic(choice) {
            obj["tool_choice"] = mapped;
        }
    }
    // Extended thinking requires default sampling parameters on Anthropic.
    if !thinking_enabled {
        if let Some(t) = req.temperature {
            obj["temperature"] = json!(t);
        }
        if let Some(p) = req.top_p {
            obj["top_p"] = json!(p);
        }
    }
    if !req.stop.is_empty() {
        obj["stop_sequences"] = Value::Array(req.stop.iter().cloned().map(Value::String).collect());
    }

    obj
}

fn tool_choice_to_anthropic(choice: &Value) -> Option<Value> {
    match choice {
        Value::String(s) => match s.as_str() {
            "auto" => Some(json!({ "type": "auto" })),
            "required" => Some(json!({ "type": "any" })),
            "none" => Some(json!({ "type": "none" })),
            _ => None,
        },
        Value::Object(obj) => {
            if let Some(t) = obj.get("type").and_then(Value::as_str) {
                match t {
                    "auto" | "any" | "none" => Some(json!({ "type": t })),
                    "tool" => {
                        let name = obj.get("name").and_then(Value::as_str)?;
                        Some(json!({ "type": "tool", "name": name }))
                    }
                    "function" => {
                        let name = obj
                            .get("function")
                            .and_then(|f| f.get("name"))
                            .and_then(Value::as_str)?;
                        Some(json!({ "type": "tool", "name": name }))
                    }
                    _ => None,
                }
            } else {
                None
            }
        }
        _ => None,
    }
}

pub fn tool_choice_to_openai(choice: &Value) -> Option<Value> {
    match choice {
        Value::String(s) => Some(Value::String(s.clone())),
        Value::Object(obj) => {
            let t = obj.get("type").and_then(Value::as_str)?;
            match t {
                "auto" | "any" | "none" => {
                    let mapped = match t {
                        "auto" => "auto",
                        "any" => "required",
                        _ => "none",
                    };
                    Some(Value::String(mapped.into()))
                }
                "tool" => {
                    let name = obj.get("name").and_then(Value::as_str)?;
                    Some(json!({ "type": "function", "function": { "name": name } }))
                }
                "function" => Some(choice.clone()),
                _ => None,
            }
        }
        _ => None,
    }
}

pub fn decode_response(body: &Value) -> Result<Response, CodecError> {
    if body.get("type").and_then(Value::as_str) == Some("error") {
        let msg = body
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("Anthropic upstream error");
        return Err(CodecError::msg(msg.to_string()));
    }

    let content = body
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| CodecError::msg("Anthropic response missing `content` array"))?;

    let mut text = String::new();
    let mut thinking = Vec::new();
    let mut tool_calls = Vec::new();
    for b in content {
        match b.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(t) = b.get("text").and_then(Value::as_str) {
                    text.push_str(t);
                }
            }
            Some("thinking") => {
                if let Some(t) = b.get("thinking").and_then(Value::as_str) {
                    if !t.is_empty() {
                        thinking.push(t.to_string());
                    }
                }
            }
            Some("tool_use") => {
                let id = b
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let name = b
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let input = b.get("input").cloned().unwrap_or_else(|| json!({}));
                tool_calls.push(ToolCall { id, name, input });
            }
            _ => {}
        }
    }

    let stop_reason = match body.get("stop_reason").and_then(Value::as_str) {
        Some("max_tokens") => FinishReason::Length,
        Some("tool_use") => FinishReason::ToolCalls,
        Some("refusal") => FinishReason::ContentFilter,
        _ => {
            if !tool_calls.is_empty() {
                FinishReason::ToolCalls
            } else {
                FinishReason::Stop
            }
        }
    };

    let usage = usage_from_anthropic(body.get("usage").unwrap_or(&Value::Null));

    Ok(Response {
        id: body
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("msg_agentx")
            .to_string(),
        model: body
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        text,
        thinking,
        tool_calls,
        stop_reason,
        usage,
    })
}

pub(crate) fn usage_from_anthropic(u: &Value) -> Usage {
    let input = u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
    let output = u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
    let cache_read = u
        .get("cache_read_input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_write = u
        .get("cache_creation_input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let prompt = input + cache_read + cache_write;
    Usage::new(prompt, output, prompt + output).with_cache(cache_read, cache_write)
}

fn usage_to_anthropic(usage: &Usage) -> Value {
    let mut out = json!({
        "input_tokens": usage.uncached_prompt_tokens(),
        "output_tokens": usage.completion_tokens,
    });
    if usage.cache_read_tokens > 0 {
        out["cache_read_input_tokens"] = json!(usage.cache_read_tokens);
    }
    if usage.cache_write_tokens > 0 {
        out["cache_creation_input_tokens"] = json!(usage.cache_write_tokens);
    }
    out
}

pub fn encode_response(resp: &Response, requested_model: &str) -> Value {
    let mut content: Vec<Value> = Vec::new();
    for thought in &resp.thinking {
        if !thought.is_empty() {
            content.push(json!({
                "type": "thinking",
                "thinking": thought,
                "signature": "",
            }));
        }
    }
    if !resp.text.is_empty() {
        content.push(json!({ "type": "text", "text": resp.text }));
    }
    for tc in &resp.tool_calls {
        content.push(json!({
            "type": "tool_use",
            "id": tc.id,
            "name": tc.name,
            "input": tc.input,
        }));
    }
    if content.is_empty() {
        content.push(json!({ "type": "text", "text": "" }));
    }

    let stop_reason = match resp.stop_reason {
        FinishReason::Length => "max_tokens",
        FinishReason::ToolCalls => "tool_use",
        _ => {
            if !resp.tool_calls.is_empty() {
                "tool_use"
            } else {
                "end_turn"
            }
        }
    };

    json!({
        "id": if resp.id.starts_with("msg_") { resp.id.clone() } else { format!("msg_{}", resp.id) },
        "type": "message",
        "role": "assistant",
        "model": requested_model,
        "content": content,
        "stop_reason": stop_reason,
        "stop_sequence": null,
        "usage": usage_to_anthropic(&resp.usage),
    })
}

/// Stateful decoder for Anthropic SSE payloads.
pub struct AnthropicStreamDecoder {
    started: bool,
    open_blocks: BTreeSet<usize>,
    saw_tool: bool,
    usage: Usage,
    delta_emitted: bool,
    finished: bool,
}

impl AnthropicStreamDecoder {
    pub fn new() -> Self {
        Self {
            started: false,
            open_blocks: BTreeSet::new(),
            saw_tool: false,
            usage: Usage::default(),
            delta_emitted: false,
            finished: false,
        }
    }

    pub fn push_data(&mut self, data: &str) -> Vec<StreamEvent> {
        if self.finished {
            return Vec::new();
        }
        let Ok(value) = serde_json::from_str::<Value>(data.trim()) else {
            return Vec::new();
        };
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        let mut out = Vec::new();

        match kind {
            "message_start" => {
                self.started = true;
                if let Some(msg) = value.get("message") {
                    let id = msg
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("msg_stream")
                        .to_string();
                    let model = msg
                        .get("model")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if let Some(u) = msg.get("usage") {
                        self.usage = usage_from_anthropic(u);
                    }
                    out.push(StreamEvent::MessageStart { id, model });
                }
            }
            "content_block_start" => {
                if !self.started {
                    self.started = true;
                    out.push(StreamEvent::MessageStart {
                        id: "msg_stream".into(),
                        model: "".into(),
                    });
                }
                let index = value.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                let block = value.get("content_block").unwrap_or(&Value::Null);
                let btype = block.get("type").and_then(Value::as_str).unwrap_or("text");
                let bkind = match btype {
                    "thinking" => BlockKind::Thinking,
                    "tool_use" => {
                        self.saw_tool = true;
                        BlockKind::ToolUse {
                            id: block
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string(),
                            name: block
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string(),
                        }
                    }
                    _ => BlockKind::Text,
                };
                self.open_blocks.insert(index);
                out.push(StreamEvent::BlockStart { index, kind: bkind });
                if btype == "text" {
                    if let Some(t) = block.get("text").and_then(Value::as_str) {
                        if !t.is_empty() {
                            out.push(StreamEvent::TextDelta {
                                index,
                                text: t.to_string(),
                            });
                        }
                    }
                }
            }
            "content_block_delta" => {
                let index = value.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                if let Some(delta) = value.get("delta") {
                    match delta.get("type").and_then(Value::as_str) {
                        Some("text_delta") => {
                            if let Some(t) = delta.get("text").and_then(Value::as_str) {
                                out.push(StreamEvent::TextDelta {
                                    index,
                                    text: t.to_string(),
                                });
                            }
                        }
                        Some("thinking_delta") => {
                            if let Some(t) = delta.get("thinking").and_then(Value::as_str) {
                                out.push(StreamEvent::ThinkingDelta {
                                    index,
                                    text: t.to_string(),
                                });
                            }
                        }
                        Some("input_json_delta") => {
                            if let Some(p) = delta.get("partial_json").and_then(Value::as_str) {
                                out.push(StreamEvent::ToolArgsDelta {
                                    index,
                                    json: p.to_string(),
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            "content_block_stop" => {
                let index = value.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                self.open_blocks.remove(&index);
                out.push(StreamEvent::BlockStop { index });
            }
            "message_delta" => {
                if let Some(u) = value.get("usage") {
                    if let Some(in_t) = u
                        .get("input_tokens")
                        .and_then(Value::as_u64)
                        .filter(|n| *n > 0)
                    {
                        let read = u
                            .get("cache_read_input_tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(self.usage.cache_read_tokens);
                        let write = u
                            .get("cache_creation_input_tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(self.usage.cache_write_tokens);
                        self.usage.cache_read_tokens = read;
                        self.usage.cache_write_tokens = write;
                        self.usage.prompt_tokens = in_t + read + write;
                    }
                    if let Some(out_t) = u.get("output_tokens").and_then(Value::as_u64) {
                        self.usage.completion_tokens = out_t;
                    }
                    self.usage.total_tokens =
                        self.usage.prompt_tokens + self.usage.completion_tokens;
                }
                let stop_reason = value
                    .pointer("/delta/stop_reason")
                    .and_then(Value::as_str)
                    .map(|s| match s {
                        "max_tokens" => FinishReason::Length,
                        "tool_use" => FinishReason::ToolCalls,
                        "refusal" => FinishReason::ContentFilter,
                        _ => {
                            if self.saw_tool {
                                FinishReason::ToolCalls
                            } else {
                                FinishReason::Stop
                            }
                        }
                    });
                self.delta_emitted = true;
                out.push(StreamEvent::MessageDelta {
                    stop_reason,
                    usage: Some(self.usage),
                });
            }
            "message_stop" => {
                out.extend(self.finish());
            }
            "error" => {
                let msg = value
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("Anthropic stream error");
                out.push(StreamEvent::Error {
                    message: msg.to_string(),
                });
            }
            _ => {}
        }

        out
    }

    pub fn finish(&mut self) -> Vec<StreamEvent> {
        if self.finished {
            return Vec::new();
        }
        self.finished = true;
        let mut out = Vec::new();
        for idx in std::mem::take(&mut self.open_blocks) {
            out.push(StreamEvent::BlockStop { index: idx });
        }
        if !self.delta_emitted {
            out.push(StreamEvent::MessageDelta {
                stop_reason: Some(if self.saw_tool {
                    FinishReason::ToolCalls
                } else {
                    FinishReason::Stop
                }),
                usage: Some(self.usage),
            });
        }
        out.push(StreamEvent::MessageStop);
        out
    }
}

impl Default for AnthropicStreamDecoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Stateful encoder emitting Anthropic SSE `event:` + `data:` frames.
pub struct AnthropicStreamEncoder {
    options: StreamEncodeOptions,
    id: String,
    started: bool,
    open_blocks: BTreeSet<usize>,
    saw_tool: bool,
    usage: Usage,
    pending_stop: Option<FinishReason>,
    done: bool,
}

impl AnthropicStreamEncoder {
    pub fn new(options: StreamEncodeOptions) -> Self {
        Self {
            options,
            id: "msg_agentx_stream".to_string(),
            started: false,
            open_blocks: BTreeSet::new(),
            saw_tool: false,
            usage: Usage::default(),
            pending_stop: None,
            done: false,
        }
    }

    fn frame(&self, event: &str, extra: Value) -> String {
        let mut obj = json!({ "type": event });
        if let (Some(o), Some(e)) = (obj.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                o.insert(k.clone(), v.clone());
            }
        }
        sse_frame(Some(event), &obj)
    }

    fn ensure_started(&mut self, out: &mut Vec<String>) {
        if !self.started {
            self.started = true;
            let mut start_usage = usage_to_anthropic(&self.usage);
            start_usage["output_tokens"] = json!(0);
            out.push(self.frame(
                "message_start",
                json!({
                    "message": {
                        "id": self.id,
                        "type": "message",
                        "role": "assistant",
                        "model": self.options.model,
                        "content": [],
                        "stop_reason": null,
                        "stop_sequence": null,
                        "usage": start_usage
                    }
                }),
            ));
        }
    }

    pub fn push(&mut self, event: &StreamEvent) -> Vec<String> {
        let mut out = Vec::new();
        if self.done {
            return out;
        }
        match event {
            StreamEvent::MessageStart { id, .. } => {
                if !id.is_empty() {
                    self.id = if id.starts_with("msg_") {
                        id.clone()
                    } else {
                        format!("msg_{id}")
                    };
                }
                self.ensure_started(&mut out);
            }
            StreamEvent::BlockStart { index, kind } => {
                self.ensure_started(&mut out);
                self.open_blocks.insert(*index);
                let content_block = match kind {
                    BlockKind::Text => json!({ "type": "text", "text": "" }),
                    BlockKind::Thinking => {
                        json!({ "type": "thinking", "thinking": "", "signature": "" })
                    }
                    BlockKind::ToolUse { id, name } => {
                        self.saw_tool = true;
                        json!({ "type": "tool_use", "id": id, "name": name, "input": {} })
                    }
                };
                out.push(self.frame(
                    "content_block_start",
                    json!({ "index": index, "content_block": content_block }),
                ));
            }
            StreamEvent::TextDelta { index, text } => {
                self.ensure_started(&mut out);
                if !self.open_blocks.contains(index) {
                    self.open_blocks.insert(*index);
                    out.push(self.frame(
                        "content_block_start",
                        json!({ "index": index, "content_block": { "type": "text", "text": "" } }),
                    ));
                }
                out.push(self.frame(
                    "content_block_delta",
                    json!({ "index": index, "delta": { "type": "text_delta", "text": text } }),
                ));
            }
            StreamEvent::ThinkingDelta { index, text } => {
                self.ensure_started(&mut out);
                if !self.open_blocks.contains(index) {
                    self.open_blocks.insert(*index);
                    out.push(self.frame("content_block_start", json!({ "index": index, "content_block": { "type": "thinking", "thinking": "", "signature": "" } })));
                }
                out.push(self.frame("content_block_delta", json!({ "index": index, "delta": { "type": "thinking_delta", "thinking": text } })));
            }
            StreamEvent::ToolArgsDelta { index, json: args } => {
                self.ensure_started(&mut out);
                out.push(self.frame("content_block_delta", json!({ "index": index, "delta": { "type": "input_json_delta", "partial_json": args } })));
            }
            StreamEvent::BlockStop { index } => {
                self.ensure_started(&mut out);
                if self.open_blocks.remove(index) {
                    out.push(self.frame("content_block_stop", json!({ "index": index })));
                }
            }
            StreamEvent::MessageDelta { stop_reason, usage } => {
                if let Some(u) = usage {
                    merge_usage(&mut self.usage, *u);
                }
                if let Some(r) = stop_reason {
                    self.pending_stop = Some(*r);
                }
            }
            StreamEvent::MessageStop => {
                out.extend(self.finish());
            }
            StreamEvent::Error { message } => {
                out.push(self.frame(
                    "error",
                    json!({ "error": { "type": "api_error", "message": message } }),
                ));
                self.done = true;
            }
        }
        out
    }

    pub fn finish(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        if self.done {
            return out;
        }
        self.ensure_started(&mut out);

        for idx in std::mem::take(&mut self.open_blocks) {
            out.push(self.frame("content_block_stop", json!({ "index": idx })));
        }

        let stop_reason = match self.pending_stop.take().unwrap_or(if self.saw_tool {
            FinishReason::ToolCalls
        } else {
            FinishReason::Stop
        }) {
            FinishReason::Length => "max_tokens",
            FinishReason::ToolCalls => "tool_use",
            _ => {
                if self.saw_tool {
                    "tool_use"
                } else {
                    "end_turn"
                }
            }
        };

        out.push(self.frame(
            "message_delta",
            json!({
                "delta": { "stop_reason": stop_reason, "stop_sequence": null },
                "usage": usage_to_anthropic(&self.usage)
            }),
        ));
        out.push(self.frame("message_stop", json!({})));
        self.done = true;
        out
    }
}
