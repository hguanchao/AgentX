//! OpenAI Responses (`/v1/responses`) wire codec.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{json, Value};

use super::{merge_usage, sse_frame, CodecError, StreamEncodeOptions};
use crate::codec::openai_chat::{chrono_like_now, parse_arguments};
use crate::ir::{
    normalize_effort, plain_text_of, BlockKind, ContentBlock, FinishReason, ImageBlock, Message,
    ReasoningConfig, Request, Response, Role, StreamEvent, ToolCall, ToolSpec, Usage,
};

pub fn decode_request(body: &Value) -> Result<Request, CodecError> {
    let obj = body
        .as_object()
        .ok_or_else(|| CodecError::msg("Responses request body must be an object"))?;
    let model = obj
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| CodecError::msg("`model` is required"))?
        .to_string();

    let mut system = Vec::new();
    if let Some(instr) = obj.get("instructions").and_then(Value::as_str) {
        if !instr.is_empty() {
            system.push(instr.to_string());
        }
    }

    let mut messages: Vec<Message> = Vec::new();
    let mut pending_thinking: Vec<ContentBlock> = Vec::new();
    match obj.get("input") {
        Some(Value::String(s)) => {
            if !s.is_empty() {
                messages.push(Message {
                    role: Role::User,
                    blocks: vec![ContentBlock::Text(s.clone())],
                });
            }
        }
        Some(Value::Array(items)) => {
            for item in items {
                let item_type = item.get("type").and_then(Value::as_str);
                match item_type {
                    Some("function_call") => {
                        let id = item
                            .get("call_id")
                            .or_else(|| item.get("id"))
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let name = item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let input = parse_arguments(item.get("arguments"));
                        let mut blocks: Vec<ContentBlock> = std::mem::take(&mut pending_thinking);
                        blocks.push(ContentBlock::ToolUse { id, name, input });
                        messages.push(Message {
                            role: Role::Assistant,
                            blocks,
                        });
                    }
                    Some("function_call_output") => {
                        pending_thinking.clear();
                        let id = item
                            .get("call_id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let empty_str = Value::String(String::new());
                        let out_val = item.get("output").unwrap_or(&empty_str);
                        let content = match out_val.as_str() {
                            Some(s) => s.to_string(),
                            None => plain_text_of(out_val),
                        };
                        messages.push(Message {
                            role: Role::Tool,
                            blocks: vec![ContentBlock::ToolResult {
                                tool_use_id: id,
                                content: if content.is_empty() {
                                    out_val.to_string()
                                } else {
                                    content
                                },
                                is_error: false,
                            }],
                        });
                    }
                    Some("reasoning") => {
                        // Keep visible reasoning summaries for cross-protocol translation.
                        // Opaque encrypted reasoning is preserved by the same-protocol fast path.
                        let mut summary_text = Vec::new();
                        if let Some(summary) = item.get("summary").and_then(Value::as_array) {
                            for part in summary {
                                if let Some(t) = part.get("text").and_then(Value::as_str) {
                                    if !t.is_empty() {
                                        summary_text.push(t.to_string());
                                    }
                                }
                            }
                        }
                        if let Some(content) = item.get("content").and_then(Value::as_array) {
                            for part in content {
                                if let Some(t) = part.get("text").and_then(Value::as_str) {
                                    if !t.is_empty() {
                                        summary_text.push(t.to_string());
                                    }
                                }
                            }
                        }
                        let text = summary_text.join("\n");
                        if !text.is_empty() {
                            pending_thinking.push(ContentBlock::Thinking {
                                text,
                                signature: None,
                            });
                        }
                    }
                    _ => {
                        let role = match item.get("role").and_then(Value::as_str) {
                            Some("assistant") => Role::Assistant,
                            Some("system") => Role::System,
                            Some("developer") => Role::Developer,
                            _ => Role::User,
                        };
                        if role != Role::Assistant {
                            pending_thinking.clear();
                        }
                        let mut blocks = if role == Role::Assistant {
                            std::mem::take(&mut pending_thinking)
                        } else {
                            Vec::new()
                        };
                        match item.get("content").unwrap_or(&Value::Null) {
                            Value::String(s) => {
                                if !s.is_empty() {
                                    blocks.push(ContentBlock::Text(s.clone()));
                                }
                            }
                            Value::Array(parts) => {
                                for p in parts {
                                    match p.get("type").and_then(Value::as_str) {
                                        Some("input_image" | "image_url") => {
                                            let (url, part_detail) =
                                                match p.get("image_url").or_else(|| p.get("url")) {
                                                    Some(Value::String(url)) => (
                                                        Some(url.as_str()),
                                                        p.get("detail").and_then(Value::as_str),
                                                    ),
                                                    Some(obj) => (
                                                        obj.get("url").and_then(Value::as_str),
                                                        obj.get("detail")
                                                            .and_then(Value::as_str)
                                                            .or_else(|| {
                                                                p.get("detail")
                                                                    .and_then(Value::as_str)
                                                            }),
                                                    ),
                                                    None => (
                                                        p.get("file_url").and_then(Value::as_str),
                                                        p.get("detail").and_then(Value::as_str),
                                                    ),
                                                };
                                            if let Some(url) = url.filter(|u| !u.trim().is_empty())
                                            {
                                                blocks.push(ContentBlock::Image(
                                                    ImageBlock::from_url(
                                                        url,
                                                        part_detail.map(str::to_string),
                                                    ),
                                                ));
                                            }
                                        }
                                        _ => {
                                            if let Some(t) = p.get("text").and_then(Value::as_str) {
                                                if !t.is_empty() {
                                                    blocks.push(ContentBlock::Text(t.to_string()));
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                        if role == Role::System || role == Role::Developer {
                            for b in &blocks {
                                if let ContentBlock::Text(t) = b {
                                    system.push(t.clone());
                                }
                            }
                        } else if !blocks.is_empty() {
                            messages.push(Message { role, blocks });
                        }
                    }
                }
            }
        }
        _ => {
            return Err(CodecError::msg(
                "Responses `input` must be a string or an array of items",
            ));
        }
    }

    let mut tools = Vec::new();
    if let Some(arr) = obj.get("tools").and_then(Value::as_array) {
        for t in arr {
            if t.get("type").and_then(Value::as_str) == Some("function") {
                // Support both flat Responses tool and nested Chat tool shape.
                if let Some(flat_name) = t.get("name").and_then(Value::as_str) {
                    tools.push(ToolSpec {
                        name: flat_name.to_string(),
                        description: t
                            .get("description")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        parameters: t
                            .get("parameters")
                            .cloned()
                            .unwrap_or_else(|| json!({"type":"object"})),
                    });
                } else if let Some(f) = t.get("function") {
                    if let Some(name) = f.get("name").and_then(Value::as_str) {
                        tools.push(ToolSpec {
                            name: name.to_string(),
                            description: f
                                .get("description")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            parameters: f
                                .get("parameters")
                                .cloned()
                                .unwrap_or_else(|| json!({"type":"object"})),
                        });
                    }
                }
            }
        }
    }

    let tool_choice = obj
        .get("tool_choice")
        .map(normalize_tool_choice_for_ir)
        .transpose()?
        .flatten();

    let mut reasoning = ReasoningConfig::default();
    if let Some(r) = obj.get("reasoning") {
        if let Some(effort) = r.get("effort").and_then(Value::as_str) {
            reasoning.effort = Some(normalize_effort(effort).unwrap_or_else(|| effort.to_string()));
        }
        reasoning.summary = r
            .get("summary")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    let reasoning = (!reasoning.is_empty()).then_some(reasoning);

    Ok(Request {
        model,
        system,
        messages,
        tools,
        tool_choice,
        temperature: obj.get("temperature").and_then(Value::as_f64),
        top_p: obj.get("top_p").and_then(Value::as_f64),
        max_tokens: obj.get("max_output_tokens").and_then(Value::as_u64),
        stop: Vec::new(),
        stream: obj.get("stream").and_then(Value::as_bool).unwrap_or(false),
        reasoning,
        prompt_cache_key: obj
            .get("prompt_cache_key")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        prompt_cache_retention: obj
            .get("prompt_cache_retention")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        cache_control_requested: false,
        extra: Default::default(),
    })
}

fn normalize_tool_choice_for_ir(choice: &Value) -> Result<Option<Value>, CodecError> {
    match choice {
        Value::String(s) => Ok(Some(Value::String(s.clone()))),
        Value::Object(obj) => {
            if let Some(name) = obj.get("name").and_then(Value::as_str) {
                if obj.get("type").and_then(Value::as_str) == Some("function") {
                    return Ok(Some(
                        json!({ "type": "function", "function": { "name": name } }),
                    ));
                }
            }
            Ok(Some(choice.clone()))
        }
        _ => Ok(None),
    }
}

pub fn encode_request(req: &Request) -> Value {
    let mut input: Vec<Value> = Vec::new();
    for m in &req.messages {
        if matches!(m.role, Role::System | Role::Developer) {
            continue;
        }

        // Emit function_call_output items first so tool pairing is adjacent.
        for b in &m.blocks {
            if let ContentBlock::ToolResult {
                tool_use_id,
                content,
                ..
            } = b
            {
                input.push(json!({
                    "type": "function_call_output",
                    "call_id": tool_use_id,
                    "output": content,
                }));
            }
        }

        if m.role == Role::Tool {
            continue;
        }

        let mut text = String::new();
        let mut blocks_for_user: Vec<Value> = Vec::new();
        let mut has_images = false;
        let mut tool_items: Vec<Value> = Vec::new();
        for b in &m.blocks {
            match b {
                ContentBlock::Text(t) => {
                    text.push_str(t);
                    if matches!(m.role, Role::User) && !t.is_empty() {
                        blocks_for_user.push(json!({ "type": "input_text", "text": t }));
                    }
                }
                ContentBlock::Image(image) if matches!(m.role, Role::User) => {
                    has_images = true;
                    let mut item = json!({
                        "type": "input_image",
                        "image_url": image.url_string(),
                    });
                    if let Some(detail) = &image.detail {
                        item["detail"] = Value::String(detail.clone());
                    }
                    blocks_for_user.push(item);
                }
                ContentBlock::ToolUse { id, name, input } => {
                    tool_items.push(json!({
                        "type": "function_call",
                        "call_id": id,
                        "name": name,
                        "arguments": serde_json::to_string(input).unwrap_or_else(|_| "{}".into()),
                    }));
                }
                _ => {}
            }
        }

        if !has_images && !text.is_empty() {
            let role = match m.role {
                Role::Assistant => "assistant",
                _ => "user",
            };
            let part_type = if role == "assistant" {
                "output_text"
            } else {
                "input_text"
            };
            input.push(json!({
                "role": role,
                "content": [{ "type": part_type, "text": text }],
            }));
        } else if has_images {
            input.push(json!({
                "role": "user",
                "content": blocks_for_user,
            }));
        }
        input.extend(tool_items);
    }

    let mut obj = json!({
        "model": req.model,
        "input": input,
        "stream": req.stream,
    });

    let system = req.system.join("\n\n");
    if !system.is_empty() {
        obj["instructions"] = Value::String(system);
    }
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                let mut item = json!({
                    "type": "function",
                    "name": t.name,
                    "parameters": if t.parameters.is_null() { json!({"type":"object"}) } else { t.parameters.clone() },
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
        if let Some(tc) = normalize_tool_choice_for_responses(choice) {
            obj["tool_choice"] = tc;
        }
    }
    if let Some(t) = req.temperature {
        obj["temperature"] = json!(t);
    }
    if let Some(p) = req.top_p {
        obj["top_p"] = json!(p);
    }
    if let Some(max) = req.max_tokens {
        obj["max_output_tokens"] = json!(max);
    }
    if let Some(reasoning) = &req.reasoning {
        let mut r = serde_json::Map::new();
        if let Some(effort) = reasoning.effective_effort() {
            r.insert(
                "effort".to_string(),
                Value::String(normalize_effort(&effort).unwrap_or(effort)),
            );
        }
        if let Some(summary) = &reasoning.summary {
            r.insert("summary".to_string(), Value::String(summary.clone()));
        } else if reasoning.include_thoughts == Some(true) {
            r.insert("summary".to_string(), Value::String("auto".to_string()));
        }
        if !r.is_empty() {
            obj["reasoning"] = Value::Object(r);
        }
    }
    if let Some(key) = &req.prompt_cache_key {
        obj["prompt_cache_key"] = Value::String(key.clone());
    }
    if let Some(retention) = &req.prompt_cache_retention {
        obj["prompt_cache_retention"] = Value::String(retention.clone());
    }

    obj
}

fn normalize_tool_choice_for_responses(choice: &Value) -> Option<Value> {
    match choice {
        Value::String(s) => Some(Value::String(s.clone())),
        Value::Object(obj) => {
            if obj.get("type").and_then(Value::as_str) == Some("function") {
                if let Some(name) = obj.get("name").and_then(Value::as_str) {
                    return Some(json!({ "type": "function", "name": name }));
                }
                if let Some(name) = obj
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(Value::as_str)
                {
                    return Some(json!({ "type": "function", "name": name }));
                }
            }
            Some(choice.clone())
        }
        _ => None,
    }
}

fn response_output_text_and_tools(value: &Value) -> (String, Vec<ToolCall>, Vec<String>) {
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    let mut thinking = Vec::new();

    if let Some(output) = value.get("output").and_then(Value::as_array) {
        for (idx, item) in output.iter().enumerate() {
            match item.get("type").and_then(Value::as_str) {
                Some("message") => {
                    if let Some(content) = item.get("content").and_then(Value::as_array) {
                        for part in content {
                            if let Some(t) = part.get("text").and_then(Value::as_str) {
                                text.push_str(t);
                            }
                        }
                    }
                }
                Some("function_call") => {
                    let id = item
                        .get("call_id")
                        .or_else(|| item.get("id"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("call_{idx}"));
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let input = parse_arguments(item.get("arguments"));
                    tool_calls.push(ToolCall { id, name, input });
                }
                Some("reasoning") => {
                    if let Some(summary) = item.get("summary").and_then(Value::as_array) {
                        for s in summary {
                            if let Some(t) = s.get("text").and_then(Value::as_str) {
                                thinking.push(t.to_string());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    (text, tool_calls, thinking)
}

pub(crate) fn usage_from_responses(value: &Value) -> Usage {
    let u = value.get("usage").unwrap_or(&Value::Null);
    let input = u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
    let output = u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
    let total = u.get("total_tokens").and_then(Value::as_u64).unwrap_or(0);
    let details = u
        .get("input_tokens_details")
        .or_else(|| u.get("prompt_tokens_details"));
    let cache_read = details
        .and_then(|d| d.get("cached_tokens"))
        .and_then(Value::as_u64)
        .or_else(|| u.get("cached_tokens").and_then(Value::as_u64))
        .unwrap_or(0);
    let cache_write = details
        .and_then(|d| d.get("cache_creation_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Usage::new(input, output, total).with_cache(cache_read, cache_write)
}

fn usage_json(usage: &Usage) -> Value {
    let mut out = json!({
        "input_tokens": usage.prompt_tokens,
        "output_tokens": usage.completion_tokens,
        "total_tokens": usage.total_tokens.max(usage.prompt_tokens + usage.completion_tokens),
    });
    if usage.cache_read_tokens > 0 {
        out["input_tokens_details"] = json!({ "cached_tokens": usage.cache_read_tokens });
    }
    out
}

fn stop_from_response_status(value: &Value, saw_tool: bool) -> FinishReason {
    let status = value.get("status").and_then(Value::as_str).unwrap_or("");
    let reason = value
        .pointer("/incomplete_details/reason")
        .and_then(Value::as_str);
    if reason == Some("max_output_tokens")
        || status == "incomplete" && reason != Some("content_filter")
    {
        FinishReason::Length
    } else if reason == Some("content_filter") {
        FinishReason::ContentFilter
    } else if saw_tool {
        FinishReason::ToolCalls
    } else {
        FinishReason::Stop
    }
}

pub fn decode_response(body: &Value) -> Result<Response, CodecError> {
    if let Some(err) = body.get("error").filter(|e| !e.is_null()) {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Responses upstream error");
        return Err(CodecError::msg(msg.to_string()));
    }
    if body.get("status").and_then(Value::as_str) == Some("failed") {
        let msg = body
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("Responses response failed");
        return Err(CodecError::msg(msg.to_string()));
    }
    if body.get("output").is_none() {
        return Err(CodecError::msg("Responses body missing `output` array"));
    }

    let (text, tool_calls, thinking) = response_output_text_and_tools(body);
    let saw_tool = !tool_calls.is_empty();
    Ok(Response {
        id: body
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("resp_agentx")
            .to_string(),
        model: body
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        text,
        thinking,
        tool_calls,
        stop_reason: stop_from_response_status(body, saw_tool),
        usage: usage_from_responses(body),
    })
}

pub fn encode_response(resp: &Response, requested_model: &str) -> Value {
    let mut output: Vec<Value> = Vec::new();
    if !resp.thinking.is_empty() {
        output.push(json!({
            "type": "reasoning",
            "id": format!("rs_{}", resp.id),
            "summary": resp
                .thinking
                .iter()
                .filter(|t| !t.is_empty())
                .map(|t| json!({ "type": "summary_text", "text": t }))
                .collect::<Vec<_>>(),
        }));
    }
    if !resp.text.is_empty() {
        output.push(message_item(&format!("msg_{}", resp.id), &resp.text));
    }
    for tc in &resp.tool_calls {
        output.push(json!({
            "type": "function_call",
            "id": format!("fc_{}", tc.id),
            "call_id": tc.id,
            "name": tc.name,
            "arguments": serde_json::to_string(&tc.input).unwrap_or_else(|_| "{}".into()),
            "status": "completed",
        }));
    }

    json!({
        "id": if resp.id.starts_with("resp_") { resp.id.clone() } else { format!("resp_{}", resp.id) },
        "object": "response",
        "created_at": chrono_like_now(),
        "status": "completed",
        "model": requested_model,
        "output": output,
        "parallel_tool_calls": true,
        "usage": usage_json(&resp.usage),
    })
}

fn message_item(item_id: &str, text: &str) -> Value {
    json!({
        "type": "message",
        "id": item_id,
        "status": "completed",
        "role": "assistant",
        "content": [{ "type": "output_text", "text": text, "annotations": [] }],
    })
}

/// Stateful decoder for upstream Responses SSE `data:` events.
pub struct ResponsesStreamDecoder {
    started: bool,
    next_index: usize,
    text_blocks_by_item: HashMap<String, usize>,
    think_blocks_by_item: HashMap<String, usize>,
    tool_blocks_by_item: HashMap<String, usize>,
    open_blocks: BTreeSet<usize>,
    closed: HashSet<usize>,
    saw_tool: bool,
    usage: Usage,
    finished: bool,
}

impl ResponsesStreamDecoder {
    pub fn new() -> Self {
        Self {
            started: false,
            next_index: 0,
            text_blocks_by_item: HashMap::new(),
            think_blocks_by_item: HashMap::new(),
            tool_blocks_by_item: HashMap::new(),
            open_blocks: BTreeSet::new(),
            closed: HashSet::new(),
            saw_tool: false,
            usage: Usage::default(),
            finished: false,
        }
    }

    fn close_block(&mut self, idx: usize, out: &mut Vec<StreamEvent>) {
        if self.closed.insert(idx) {
            self.open_blocks.remove(&idx);
            out.push(StreamEvent::BlockStop { index: idx });
        }
    }

    fn item_key(value: &Value) -> String {
        value
            .get("item_id")
            .or_else(|| value.get("output_index"))
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string())
            })
            .unwrap_or_else(|| "default".to_string())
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
            "response.created" => {
                self.started = true;
                let resp = value.get("response").unwrap_or(&Value::Null);
                out.push(StreamEvent::MessageStart {
                    id: resp
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("resp_stream")
                        .to_string(),
                    model: resp
                        .get("model")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                });
            }
            "response.output_item.added" => {
                if !self.started {
                    self.started = true;
                    out.push(StreamEvent::MessageStart {
                        id: "resp_stream".into(),
                        model: String::new(),
                    });
                }
                if let Some(item) = value.get("item") {
                    if item.get("type").and_then(Value::as_str) == Some("function_call") {
                        self.saw_tool = true;
                        let idx = self.next_index;
                        self.next_index += 1;
                        self.open_blocks.insert(idx);
                        let item_id = item
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or_else(|| Self::item_key(&value));
                        self.tool_blocks_by_item.insert(item_id, idx);
                        let call_id = item
                            .get("call_id")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or_else(|| Self::item_key(&value));
                        let name = item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        out.push(StreamEvent::BlockStart {
                            index: idx,
                            kind: BlockKind::ToolUse { id: call_id, name },
                        });
                        if let Some(args) = item
                            .get("arguments")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            out.push(StreamEvent::ToolArgsDelta {
                                index: idx,
                                json: args.to_string(),
                            });
                        }
                    }
                }
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                if let Some(text) = value.get("delta").and_then(Value::as_str) {
                    if text.is_empty() {
                        return out;
                    }
                    if !self.started {
                        self.started = true;
                        out.push(StreamEvent::MessageStart {
                            id: "resp_stream".into(),
                            model: String::new(),
                        });
                    }
                    let key = format!("reasoning:{}", Self::item_key(&value));
                    let idx = match self.think_blocks_by_item.get(&key) {
                        Some(&i) => i,
                        None => {
                            let i = self.next_index;
                            self.next_index += 1;
                            self.think_blocks_by_item.insert(key, i);
                            self.open_blocks.insert(i);
                            out.push(StreamEvent::BlockStart {
                                index: i,
                                kind: BlockKind::Thinking,
                            });
                            i
                        }
                    };
                    out.push(StreamEvent::ThinkingDelta {
                        index: idx,
                        text: text.to_string(),
                    });
                }
            }
            "response.output_text.delta" => {
                if let Some(text) = value.get("delta").and_then(Value::as_str) {
                    if text.is_empty() {
                        return out;
                    }
                    let key = Self::item_key(&value);
                    let idx = match self.text_blocks_by_item.get(&key) {
                        Some(&i) => i,
                        None => {
                            let i = self.next_index;
                            self.next_index += 1;
                            self.text_blocks_by_item.insert(key, i);
                            self.open_blocks.insert(i);
                            out.push(StreamEvent::BlockStart {
                                index: i,
                                kind: BlockKind::Text,
                            });
                            i
                        }
                    };
                    out.push(StreamEvent::TextDelta {
                        index: idx,
                        text: text.to_string(),
                    });
                }
            }
            "response.function_call_arguments.delta" => {
                let key = Self::item_key(&value);
                let idx = match self.tool_blocks_by_item.get(&key) {
                    Some(&i) => i,
                    None => {
                        let i = self.next_index;
                        self.next_index += 1;
                        self.tool_blocks_by_item.insert(key.clone(), i);
                        self.open_blocks.insert(i);
                        self.saw_tool = true;
                        out.push(StreamEvent::BlockStart {
                            index: i,
                            kind: BlockKind::ToolUse {
                                id: key.clone(),
                                name: String::new(),
                            },
                        });
                        i
                    }
                };
                if let Some(args) = value.get("delta").and_then(Value::as_str) {
                    if !args.is_empty() {
                        out.push(StreamEvent::ToolArgsDelta {
                            index: idx,
                            json: args.to_string(),
                        });
                    }
                }
            }
            "response.output_item.done" => {
                if let Some(item) = value.get("item") {
                    match item.get("type").and_then(Value::as_str) {
                        Some("function_call") => {
                            let item_id = item
                                .get("id")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                                .unwrap_or_else(|| Self::item_key(&value));
                            if let Some(&idx) = self.tool_blocks_by_item.get(&item_id) {
                                self.close_block(idx, &mut out);
                            } else {
                                // Item arrived only at done (no prior streaming events).
                                self.saw_tool = true;
                                let idx = self.next_index;
                                self.next_index += 1;
                                out.push(StreamEvent::BlockStart {
                                    index: idx,
                                    kind: BlockKind::ToolUse {
                                        id: item
                                            .get("call_id")
                                            .and_then(Value::as_str)
                                            .unwrap_or(&item_id)
                                            .to_string(),
                                        name: item
                                            .get("name")
                                            .and_then(Value::as_str)
                                            .unwrap_or_default()
                                            .to_string(),
                                    },
                                });
                                let args = item
                                    .get("arguments")
                                    .and_then(Value::as_str)
                                    .unwrap_or("{}");
                                out.push(StreamEvent::ToolArgsDelta {
                                    index: idx,
                                    json: args.to_string(),
                                });
                                self.closed.insert(idx);
                                out.push(StreamEvent::BlockStop { index: idx });
                            }
                        }
                        Some("reasoning") => {
                            let item_id = item
                                .get("id")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                                .unwrap_or_else(|| Self::item_key(&value));
                            let key = format!("reasoning:{item_id}");
                            if let Some(&idx) = self.think_blocks_by_item.get(&key) {
                                self.close_block(idx, &mut out);
                            }
                        }
                        Some("message") => {
                            if let Some(text) =
                                item.pointer("/content/0/text").and_then(Value::as_str)
                            {
                                if self.text_blocks_by_item.is_empty() && !text.is_empty() {
                                    let idx = self.next_index;
                                    self.next_index += 1;
                                    self.closed.insert(idx);
                                    out.push(StreamEvent::BlockStart {
                                        index: idx,
                                        kind: BlockKind::Text,
                                    });
                                    out.push(StreamEvent::TextDelta {
                                        index: idx,
                                        text: text.to_string(),
                                    });
                                    out.push(StreamEvent::BlockStop { index: idx });
                                }
                            }
                            for idx in self
                                .text_blocks_by_item
                                .values()
                                .copied()
                                .collect::<Vec<_>>()
                            {
                                self.close_block(idx, &mut out);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "response.completed" | "response.incomplete" | "response.done" => {
                if let Some(resp) = value.get("response") {
                    merge_usage(&mut self.usage, usage_from_responses(resp));
                }
                out.extend(
                    self.finish_with_reason(
                        value
                            .get("response")
                            .map(|r| stop_from_response_status(r, self.saw_tool)),
                    ),
                );
            }
            "error" => {
                let msg = value
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("Responses stream error");
                out.push(StreamEvent::Error {
                    message: msg.to_string(),
                });
            }
            _ => {}
        }

        out
    }

    fn finish_with_reason(&mut self, external_stop: Option<FinishReason>) -> Vec<StreamEvent> {
        if self.finished {
            return Vec::new();
        }
        self.finished = true;
        let mut out = Vec::new();
        let indices: Vec<usize> = self.open_blocks.iter().copied().collect();
        for idx in indices {
            self.close_block(idx, &mut out);
        }
        out.push(StreamEvent::MessageDelta {
            stop_reason: Some(external_stop.unwrap_or(if self.saw_tool {
                FinishReason::ToolCalls
            } else {
                FinishReason::Stop
            })),
            usage: Some(self.usage),
        });
        out.push(StreamEvent::MessageStop);
        out
    }

    pub fn finish(&mut self) -> Vec<StreamEvent> {
        self.finish_with_reason(None)
    }
}

impl Default for ResponsesStreamDecoder {
    fn default() -> Self {
        Self::new()
    }
}

enum Slot {
    Text {
        item_id: String,
        text: String,
        closed: bool,
    },
    Reasoning {
        item_id: String,
        text: String,
        closed: bool,
    },
    Tool {
        item_id: String,
        call_id: String,
        name: String,
        args: String,
        closed: bool,
    },
}

/// Stateful encoder for client-facing OpenAI Responses SSE streams.
pub struct ResponsesStreamEncoder {
    options: StreamEncodeOptions,
    response_id: String,
    seq: u64,
    created_emitted: bool,
    slot_by_block: HashMap<usize, usize>,
    slots: Vec<Slot>,
    usage: Usage,
    pending_stop: Option<FinishReason>,
    completed: bool,
}

impl ResponsesStreamEncoder {
    pub fn new(options: StreamEncodeOptions) -> Self {
        let now = chrono_like_now();
        Self {
            options,
            response_id: format!("resp_agentx_{now}"),
            seq: 0,
            created_emitted: false,
            slot_by_block: HashMap::new(),
            slots: Vec::new(),
            usage: Usage::default(),
            pending_stop: None,
            completed: false,
        }
    }

    fn frame(&mut self, event: &str, extra: Value) -> String {
        let seq = self.seq;
        self.seq += 1;
        let mut obj = json!({ "type": event, "sequence_number": seq });
        if let (Some(o), Some(e)) = (obj.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                o.insert(k.clone(), v.clone());
            }
        }
        sse_frame(Some(event), &obj)
    }

    fn response_object(&self, status: &str, output: Value, completed: bool) -> Value {
        let mut r = json!({
            "id": self.response_id,
            "object": "response",
            "created_at": chrono_like_now(),
            "status": status,
            "model": self.options.model,
            "output": output,
            "parallel_tool_calls": true,
        });
        if completed {
            r["usage"] = usage_json(&self.usage);
        }
        r
    }

    fn ensure_created(&mut self, out: &mut Vec<String>) {
        if !self.created_emitted {
            self.created_emitted = true;
            let resp = self.response_object("in_progress", json!([]), false);
            out.push(self.frame("response.created", json!({ "response": resp })));
        }
    }

    fn ensure_text_slot(&mut self, block_index: usize, out: &mut Vec<String>) -> usize {
        self.ensure_created(out);
        if let Some(&pos) = self.slot_by_block.get(&block_index) {
            return pos;
        }
        let output_index = self.slots.len();
        let item_id = format!("msg_{}_{}", self.response_id, output_index);
        self.slot_by_block.insert(block_index, output_index);
        self.slots.push(Slot::Text {
            item_id: item_id.clone(),
            text: String::new(),
            closed: false,
        });
        out.push(self.frame("response.output_item.added", json!({
            "output_index": output_index,
            "item": { "type": "message", "id": item_id, "status": "in_progress", "role": "assistant", "content": [] }
        })));
        out.push(self.frame(
            "response.content_part.added",
            json!({
                "item_id": item_id,
                "output_index": output_index,
                "content_index": 0,
                "part": { "type": "output_text", "text": "", "annotations": [] }
            }),
        ));
        output_index
    }

    fn close_text_slot(&mut self, pos: usize, out: &mut Vec<String>) {
        let (item_id, text) = match &mut self.slots[pos] {
            Slot::Text {
                item_id,
                text,
                closed,
            } => {
                if *closed {
                    return;
                }
                *closed = true;
                (item_id.clone(), text.clone())
            }
            _ => return,
        };
        let output_index = pos;
        out.push(self.frame("response.output_text.done", json!({
            "item_id": item_id, "output_index": output_index, "content_index": 0, "text": text, "logprobs": []
        })));
        out.push(self.frame(
            "response.content_part.done",
            json!({
                "item_id": item_id, "output_index": output_index, "content_index": 0,
                "part": { "type": "output_text", "text": text, "annotations": [] }
            }),
        ));
        out.push(self.frame(
            "response.output_item.done",
            json!({
                "output_index": output_index,
                "item": message_item(&item_id, &text),
            }),
        ));
    }

    fn ensure_reasoning_slot(&mut self, block_index: usize, out: &mut Vec<String>) -> usize {
        self.ensure_created(out);
        if let Some(&pos) = self.slot_by_block.get(&block_index) {
            return pos;
        }
        let output_index = self.slots.len();
        let item_id = format!("rs_{}_{}", self.response_id, output_index);
        self.slot_by_block.insert(block_index, output_index);
        self.slots.push(Slot::Reasoning {
            item_id: item_id.clone(),
            text: String::new(),
            closed: false,
        });
        out.push(self.frame(
            "response.output_item.added",
            json!({
                "output_index": output_index,
                "item": {
                    "type": "reasoning",
                    "id": item_id,
                    "status": "in_progress",
                    "summary": []
                }
            }),
        ));
        output_index
    }

    fn close_reasoning_slot(&mut self, pos: usize, out: &mut Vec<String>) {
        let (item_id, text) = match &mut self.slots[pos] {
            Slot::Reasoning {
                item_id,
                text,
                closed,
            } => {
                if *closed {
                    return;
                }
                *closed = true;
                (item_id.clone(), text.clone())
            }
            _ => return,
        };
        out.push(self.frame(
            "response.reasoning_summary_text.done",
            json!({
                "item_id": item_id,
                "output_index": pos,
                "summary_index": 0,
                "text": text,
            }),
        ));
        let summary = if text.is_empty() {
            json!([])
        } else {
            json!([{ "type": "summary_text", "text": text }])
        };
        out.push(self.frame(
            "response.output_item.done",
            json!({
                "output_index": pos,
                "item": {
                    "type": "reasoning",
                    "id": item_id,
                    "status": "completed",
                    "summary": summary,
                }
            }),
        ));
    }

    fn close_tool_slot(&mut self, pos: usize, out: &mut Vec<String>) {
        let (item_id, call_id, name, args) = match &mut self.slots[pos] {
            Slot::Tool {
                item_id,
                call_id,
                name,
                args,
                closed,
            } => {
                if *closed {
                    return;
                }
                *closed = true;
                (item_id.clone(), call_id.clone(), name.clone(), args.clone())
            }
            _ => return,
        };
        let args_str = if args.trim().is_empty() {
            "{}".to_string()
        } else {
            args
        };
        out.push(self.frame(
            "response.function_call_arguments.done",
            json!({
                "item_id": item_id, "output_index": pos, "arguments": args_str
            }),
        ));
        out.push(self.frame(
            "response.output_item.done",
            json!({
                "output_index": pos,
                "item": {
                    "type": "function_call",
                    "id": item_id,
                    "call_id": call_id,
                    "name": name,
                    "arguments": args_str,
                    "status": "completed",
                }
            }),
        ));
    }

    pub fn push(&mut self, event: &StreamEvent) -> Vec<String> {
        let mut out = Vec::new();
        if self.completed {
            return out;
        }
        match event {
            StreamEvent::MessageStart { id, .. } => {
                if !id.is_empty() {
                    self.response_id = if id.starts_with("resp_") {
                        id.clone()
                    } else {
                        format!("resp_{id}")
                    };
                }
                self.ensure_created(&mut out);
            }
            StreamEvent::TextDelta { index, text } if !text.is_empty() => {
                let pos = self.ensure_text_slot(*index, &mut out);
                if let Some(Slot::Text {
                    text: buf, item_id, ..
                }) = self.slots.get_mut(pos)
                {
                    buf.push_str(text);
                    let item_id = item_id.clone();
                    out.push(self.frame("response.output_text.delta", json!({
                        "item_id": item_id, "output_index": pos, "content_index": 0, "delta": text, "logprobs": []
                    })));
                }
            }
            StreamEvent::ThinkingDelta { index, text } if !text.is_empty() => {
                let pos = self.ensure_reasoning_slot(*index, &mut out);
                if let Some(Slot::Reasoning {
                    text: buf, item_id, ..
                }) = self.slots.get_mut(pos)
                {
                    buf.push_str(text);
                    let item_id = item_id.clone();
                    out.push(self.frame("response.reasoning_summary_text.delta", json!({
                        "item_id": item_id, "output_index": pos, "summary_index": 0, "delta": text
                    })));
                }
            }
            StreamEvent::BlockStart {
                index,
                kind: BlockKind::ToolUse { id, name },
            } => {
                self.ensure_created(&mut out);
                if self.slot_by_block.contains_key(index) {
                    return out;
                }
                let pos = self.slots.len();
                let item_id = format!("fc_{}_{}", self.response_id, pos);
                self.slot_by_block.insert(*index, pos);
                self.slots.push(Slot::Tool {
                    item_id: item_id.clone(),
                    call_id: id.clone(),
                    name: name.clone(),
                    args: String::new(),
                    closed: false,
                });
                out.push(self.frame("response.output_item.added", json!({
                    "output_index": pos,
                    "item": { "type": "function_call", "id": item_id, "call_id": id, "name": name, "arguments": "", "status": "in_progress" }
                })));
            }
            StreamEvent::ToolArgsDelta { index, json: args } => {
                let pos = match self.slot_by_block.get(index).copied() {
                    Some(p) => p,
                    None => {
                        // Tool args before BlockStart: synthesize block.
                        let block_events = StreamEvent::BlockStart {
                            index: *index,
                            kind: BlockKind::ToolUse {
                                id: format!("call_{index}"),
                                name: String::new(),
                            },
                        };
                        out.extend(self.push(&block_events));
                        self.slot_by_block[index]
                    }
                };
                if let Some(Slot::Tool {
                    args: buf, item_id, ..
                }) = self.slots.get_mut(pos)
                {
                    buf.push_str(args);
                    let item_id = item_id.clone();
                    out.push(self.frame(
                        "response.function_call_arguments.delta",
                        json!({
                            "item_id": item_id, "output_index": pos, "delta": args
                        }),
                    ));
                }
            }
            StreamEvent::BlockStop { index } => {
                if let Some(&pos) = self.slot_by_block.get(index) {
                    match self.slots.get(pos) {
                        Some(Slot::Text { .. }) => self.close_text_slot(pos, &mut out),
                        Some(Slot::Reasoning { .. }) => self.close_reasoning_slot(pos, &mut out),
                        Some(Slot::Tool { .. }) => self.close_tool_slot(pos, &mut out),
                        None => {}
                    }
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
                self.ensure_created(&mut out);
                out.push(self.frame("error", json!({ "error": { "type": "server_error", "message": message, "code": "upstream_error" } })));
                self.completed = true;
            }
            _ => {}
        }
        out
    }

    pub fn finish(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        if self.completed {
            return out;
        }
        self.ensure_created(&mut out);

        for pos in 0..self.slots.len() {
            match self.slots.get(pos) {
                Some(Slot::Text { .. }) => self.close_text_slot(pos, &mut out),
                Some(Slot::Reasoning { .. }) => self.close_reasoning_slot(pos, &mut out),
                Some(Slot::Tool { .. }) => self.close_tool_slot(pos, &mut out),
                None => {}
            }
        }

        let output: Vec<Value> = self
            .slots
            .iter()
            .map(|slot| match slot {
                Slot::Text { item_id, text, .. } => message_item(item_id, text),
                Slot::Reasoning { item_id, text, .. } => {
                    let summary = if text.is_empty() {
                        json!([])
                    } else {
                        json!([{ "type": "summary_text", "text": text }])
                    };
                    json!({
                        "type": "reasoning",
                        "id": item_id,
                        "status": "completed",
                        "summary": summary,
                    })
                }
                Slot::Tool {
                    item_id,
                    call_id,
                    name,
                    args,
                    ..
                } => {
                    let args_str = if args.trim().is_empty() {
                        "{}".to_string()
                    } else {
                        args.clone()
                    };
                    json!({
                        "type": "function_call",
                        "id": item_id,
                        "call_id": call_id,
                        "name": name,
                        "arguments": args_str,
                        "status": "completed",
                    })
                }
            })
            .collect();

        let stop = self.pending_stop.take().unwrap_or(FinishReason::Stop);
        let (status, response) = match stop {
            FinishReason::Length => {
                let mut r = self.response_object("incomplete", Value::Array(output), true);
                r["incomplete_details"] = json!({ "reason": "max_output_tokens" });
                ("incomplete", r)
            }
            _ => (
                "completed",
                self.response_object("completed", Value::Array(output), true),
            ),
        };
        let _ = status;
        out.push(self.frame("response.completed", json!({ "response": response })));
        self.completed = true;
        out
    }
}
