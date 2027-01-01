//! OpenAI Chat Completions (`/v1/chat/completions`) wire codec.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

use super::{merge_usage, sse_frame, CodecError, StreamEncodeOptions};
use crate::ir::{
    fallback_tool_id, normalize_effort, plain_text_of, BlockKind, ContentBlock, FinishReason,
    ImageBlock, Message, ReasoningConfig, Request, Response, Role, StreamEvent, ToolCall, ToolSpec,
    Usage,
};

const KNOWN_REQUEST_KEYS: &[&str] = &[
    "model",
    "messages",
    "stream",
    "temperature",
    "top_p",
    "max_tokens",
    "max_completion_tokens",
    "tools",
    "tool_choice",
    "stop",
    "stream_options",
    "reasoning_effort",
    "reasoning",
    "prompt_cache_key",
    "prompt_cache_retention",
];

pub fn decode_request(body: &Value) -> Result<Request, CodecError> {
    let obj = body
        .as_object()
        .ok_or_else(|| CodecError::msg("request body must be a JSON object"))?;
    let model = obj
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| CodecError::msg("`model` is required and must be a non-empty string"))?
        .to_string();

    let mut system = Vec::new();
    let mut messages = Vec::new();
    let raw_messages = obj
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(|| CodecError::msg("`messages` is required and must be an array"))?;

    for msg in raw_messages {
        let role_str = msg.get("role").and_then(Value::as_str).unwrap_or("user");
        let content = msg.get("content").unwrap_or(&Value::Null);

        if matches!(role_str, "system" | "developer") {
            let text = plain_text_of(content);
            if !text.is_empty() {
                system.push(text);
            }
            continue;
        }

        let role = match role_str {
            "assistant" => Role::Assistant,
            "tool" => Role::Tool,
            _ => Role::User,
        };

        let mut blocks: Vec<ContentBlock> = Vec::new();
        if role == Role::Tool {
            let id = msg
                .get("tool_call_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            blocks.push(ContentBlock::ToolResult {
                tool_use_id: id,
                content: plain_text_of(content),
                is_error: false,
            });
        } else {
            match content {
                Value::String(s) if !s.is_empty() => blocks.push(ContentBlock::Text(s.clone())),
                Value::Array(parts) => {
                    for part in parts {
                        match part.get("type").and_then(Value::as_str) {
                            Some("text") => {
                                if let Some(t) = part.get("text").and_then(Value::as_str) {
                                    if !t.is_empty() {
                                        blocks.push(ContentBlock::Text(t.to_string()));
                                    }
                                }
                            }
                            Some("image_url") | Some("input_image") => {
                                let (url, detail) = match part.get("image_url") {
                                    Some(Value::String(url)) => (
                                        Some(url.as_str()),
                                        part.get("detail").and_then(Value::as_str),
                                    ),
                                    Some(obj) => (
                                        obj.get("url").and_then(Value::as_str),
                                        obj.get("detail")
                                            .and_then(Value::as_str)
                                            .or_else(|| part.get("detail").and_then(Value::as_str)),
                                    ),
                                    None => (
                                        part.get("url").and_then(Value::as_str),
                                        part.get("detail").and_then(Value::as_str),
                                    ),
                                };
                                if let Some(url) = url.filter(|u| !u.trim().is_empty()) {
                                    blocks.push(ContentBlock::Image(ImageBlock::from_url(
                                        url,
                                        detail.map(str::to_string),
                                    )));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }

            if let Some(tool_calls) = msg.get("tool_calls").and_then(Value::as_array) {
                for (idx, tc) in tool_calls.iter().enumerate() {
                    let func = tc.get("function").unwrap_or(&Value::Null);
                    let id = tc
                        .get("id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| fallback_tool_id(idx));
                    let name = func
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let input = parse_arguments(func.get("arguments"));
                    blocks.push(ContentBlock::ToolUse { id, name, input });
                }
            }
        }

        if !blocks.is_empty() {
            messages.push(Message { role, blocks });
        }
    }

    let mut tools = Vec::new();
    if let Some(arr) = obj.get("tools").and_then(Value::as_array) {
        for t in arr {
            if t.get("type").and_then(Value::as_str) == Some("function") {
                if let Some(f) = t.get("function") {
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
                                .unwrap_or_else(|| json!({"type": "object"})),
                        });
                    }
                }
            }
        }
    }

    let mut extra: Map<String, Value> = obj.clone();
    for key in KNOWN_REQUEST_KEYS {
        extra.remove(*key);
    }

    let max_tokens = obj
        .get("max_tokens")
        .and_then(Value::as_u64)
        .or_else(|| obj.get("max_completion_tokens").and_then(Value::as_u64));

    let stop = match obj.get("stop") {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    };

    let mut reasoning = ReasoningConfig::default();
    if let Some(effort) = obj.get("reasoning_effort").and_then(Value::as_str) {
        reasoning.effort = Some(normalize_effort(effort).unwrap_or_else(|| effort.to_string()));
    }
    if let Some(r) = obj.get("reasoning") {
        if reasoning.effort.is_none() {
            if let Some(effort) = r.get("effort").and_then(Value::as_str) {
                reasoning.effort =
                    Some(normalize_effort(effort).unwrap_or_else(|| effort.to_string()));
            }
        }
        if reasoning.summary.is_none() {
            reasoning.summary = r
                .get("summary")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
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
        max_tokens,
        stop,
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
        extra,
    })
}

fn normalize_tool_choice_openai(choice: &Value) -> Value {
    if choice.get("type").and_then(Value::as_str) == Some("function") {
        if let Some(name) = choice.get("name").and_then(Value::as_str) {
            return json!({ "type": "function", "function": { "name": name } });
        }
    }
    choice.clone()
}

pub fn encode_request(req: &Request) -> Value {
    let mut obj: Map<String, Value> = req.extra.clone();
    obj.insert("model".to_string(), Value::String(req.model.clone()));
    obj.insert("stream".to_string(), Value::Bool(req.stream));

    let mut messages: Vec<Value> = Vec::new();
    let sys = req.system.join("\n\n");
    if !sys.is_empty() {
        messages.push(json!({ "role": "system", "content": sys }));
    }

    for m in &req.messages {
        // Emit standalone `tool` messages for tool results so tool_call_id pairing holds.
        for block in &m.blocks {
            if let ContentBlock::ToolResult {
                tool_use_id,
                content,
                ..
            } = block
            {
                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": tool_use_id,
                    "content": content,
                }));
            }
        }

        let role = match m.role {
            Role::System | Role::Developer => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => continue,
        };

        let mut text_parts: Vec<String> = Vec::new();
        let mut image_parts: Vec<Value> = Vec::new();
        let mut tool_calls: Vec<Value> = Vec::new();
        let mut thinking: Vec<String> = Vec::new();
        for block in &m.blocks {
            match block {
                ContentBlock::Text(t) => text_parts.push(t.clone()),
                ContentBlock::Image(image) => {
                    let mut image_url = Map::new();
                    image_url.insert("url".to_string(), Value::String(image.url_string()));
                    if let Some(detail) = &image.detail {
                        image_url.insert("detail".to_string(), Value::String(detail.clone()));
                    }
                    image_parts.push(json!({
                        "type": "image_url",
                        "image_url": Value::Object(image_url),
                    }));
                }
                ContentBlock::Thinking { text, .. } => thinking.push(text.clone()),
                ContentBlock::ToolUse { id, name, input } => tool_calls.push(json!({
                    "id": id,
                    "type": "function",
                    "function": {
                        "name": name,
                        "arguments": serde_json::to_string(input).unwrap_or_else(|_| "{}".into()),
                    }
                })),
                _ => {}
            }
        }

        let text = text_parts.join("");
        let has_non_text = !tool_calls.is_empty() || !thinking.is_empty();
        if text.is_empty() && image_parts.is_empty() && !has_non_text {
            continue;
        }

        let mut item = json!({ "role": role });
        if !image_parts.is_empty() && role == "user" {
            let mut content: Vec<Value> = Vec::new();
            for block in &m.blocks {
                match block {
                    ContentBlock::Text(t) if !t.is_empty() => {
                        content.push(json!({ "type": "text", "text": t }));
                    }
                    ContentBlock::Image(image) => {
                        let mut image_url = Map::new();
                        image_url.insert("url".to_string(), Value::String(image.url_string()));
                        if let Some(detail) = &image.detail {
                            image_url.insert("detail".to_string(), Value::String(detail.clone()));
                        }
                        content.push(json!({
                            "type": "image_url",
                            "image_url": Value::Object(image_url),
                        }));
                    }
                    _ => {}
                }
            }
            item["content"] = Value::Array(content);
        } else if !text.is_empty() {
            item["content"] = Value::String(text);
        } else if !tool_calls.is_empty() {
            item["content"] = Value::Null;
        } else {
            item["content"] = Value::String(String::new());
        }
        if !thinking.is_empty() {
            item["reasoning_content"] = Value::String(thinking.join(""));
        }
        if !tool_calls.is_empty() {
            item["tool_calls"] = Value::Array(tool_calls);
        }
        messages.push(item);
    }
    obj.insert("messages".to_string(), Value::Array(messages));

    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                let mut f = json!({
                    "name": t.name,
                    "parameters": if t.parameters.is_null() { json!({"type":"object"}) } else { t.parameters.clone() },
                });
                if let Some(desc) = &t.description {
                    f["description"] = Value::String(desc.clone());
                }
                json!({ "type": "function", "function": f })
            })
            .collect();
        obj.insert("tools".to_string(), Value::Array(tools));
    }

    if let Some(choice) = &req.tool_choice {
        obj.insert(
            "tool_choice".to_string(),
            normalize_tool_choice_openai(choice),
        );
    }
    if let Some(t) = req.temperature {
        obj.insert("temperature".to_string(), json!(t));
    }
    if let Some(p) = req.top_p {
        obj.insert("top_p".to_string(), json!(p));
    }
    if let Some(max) = req.max_tokens {
        obj.insert("max_tokens".to_string(), json!(max));
    }
    if !req.stop.is_empty() {
        obj.insert(
            "stop".to_string(),
            Value::Array(req.stop.iter().cloned().map(Value::String).collect()),
        );
    }
    if let Some(reasoning) = &req.reasoning {
        if let Some(effort) = reasoning.effective_effort() {
            obj.insert(
                "reasoning_effort".to_string(),
                Value::String(normalize_effort(&effort).unwrap_or(effort)),
            );
        }
    }
    if let Some(key) = &req.prompt_cache_key {
        obj.insert("prompt_cache_key".to_string(), Value::String(key.clone()));
    }
    if let Some(retention) = &req.prompt_cache_retention {
        obj.insert(
            "prompt_cache_retention".to_string(),
            Value::String(retention.clone()),
        );
    }

    if req.stream {
        let opts = obj
            .entry("stream_options")
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(o) = opts.as_object_mut() {
            o.insert("include_usage".to_string(), Value::Bool(true));
        }
    }

    Value::Object(obj)
}

pub fn decode_response(body: &Value) -> Result<Response, CodecError> {
    if let Some(err) = body.get("error").filter(|e| !e.is_null()) {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("upstream error");
        return Err(CodecError::msg(msg.to_string()));
    }
    let choice = body
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .ok_or_else(|| CodecError::msg("OpenAI response missing `choices[0]`"))?;

    let message = choice.get("message").unwrap_or(&Value::Null);
    let text = plain_text_of(message.get("content").unwrap_or(&Value::Null));
    let mut tool_calls = Vec::new();
    if let Some(tcs) = message.get("tool_calls").and_then(Value::as_array) {
        for (idx, tc) in tcs.iter().enumerate() {
            let func = tc.get("function").unwrap_or(&Value::Null);
            tool_calls.push(ToolCall {
                id: tc
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| fallback_tool_id(idx)),
                name: func
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                input: parse_arguments(func.get("arguments")),
            });
        }
    }

    let mut thinking = Vec::new();
    if let Some(r) = message
        .get("reasoning_content")
        .or_else(|| message.get("reasoning"))
        .and_then(Value::as_str)
    {
        if !r.is_empty() {
            thinking.push(r.to_string());
        }
    }

    let stop_reason = map_finish_reason(
        choice.get("finish_reason").and_then(Value::as_str),
        !tool_calls.is_empty(),
    );
    let usage = Usage::from_value(body).unwrap_or_default();

    Ok(Response {
        id: body
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("chatcmpl-agentx")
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

fn usage_json(usage: &Usage) -> Value {
    let mut out = json!({
        "prompt_tokens": usage.prompt_tokens,
        "completion_tokens": usage.completion_tokens,
        "total_tokens": usage.total_tokens.max(usage.prompt_tokens + usage.completion_tokens),
    });
    if usage.cache_read_tokens > 0 {
        out["prompt_tokens_details"] = json!({ "cached_tokens": usage.cache_read_tokens });
    }
    out
}

pub fn encode_response(resp: &Response, requested_model: &str) -> Value {
    let mut message = json!({
        "role": "assistant",
        "content": if resp.text.is_empty() && !resp.tool_calls.is_empty() {
            Value::Null
        } else {
            Value::String(resp.text.clone())
        },
    });
    if !resp.tool_calls.is_empty() {
        message["tool_calls"] = Value::Array(
            resp.tool_calls
                .iter()
                .map(|tc| {
                    json!({
                        "id": tc.id,
                        "type": "function",
                        "function": {
                            "name": tc.name,
                            "arguments": serde_json::to_string(&tc.input).unwrap_or_else(|_| "{}".into()),
                        }
                    })
                })
                .collect(),
        );
    }
    if !resp.thinking.is_empty() {
        message["reasoning_content"] = Value::String(resp.thinking.join("\n"));
    }

    let finish = finish_to_openai(resp.stop_reason);
    json!({
        "id": if resp.id.is_empty() { "chatcmpl-agentx" } else { &resp.id },
        "object": "chat.completion",
        "created": chrono_like_now(),
        "model": requested_model,
        "choices": [{
            "index": 0,
            "message": message,
            "finish_reason": finish,
        }],
        "usage": usage_json(&resp.usage),
    })
}

pub(crate) fn chrono_like_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub(crate) fn parse_arguments(value: Option<&Value>) -> Value {
    match value {
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
        Some(Value::Object(_)) => value.cloned().unwrap_or_else(|| json!({})),
        _ => json!({}),
    }
}

pub(crate) fn map_finish_reason(raw: Option<&str>, has_tools: bool) -> FinishReason {
    let mapped = match raw {
        Some("length") | Some("max_tokens") | Some("max_output_tokens") => FinishReason::Length,
        Some("tool_calls") | Some("tool_use") => FinishReason::ToolCalls,
        Some("content_filter") | Some("content-filter") => FinishReason::ContentFilter,
        _ => FinishReason::Stop,
    };
    if mapped == FinishReason::Stop && has_tools {
        FinishReason::ToolCalls
    } else {
        mapped
    }
}

pub(crate) fn finish_to_openai(reason: FinishReason) -> &'static str {
    match reason {
        FinishReason::Stop => "stop",
        FinishReason::Length => "length",
        FinishReason::ToolCalls => "tool_calls",
        FinishReason::ContentFilter => "content_filter",
    }
}

/// Stateful decoder from OpenAI Chat SSE `data:` chunks to IR stream events.
pub struct OpenAiStreamDecoder {
    started: bool,
    next_index: usize,
    open_text: Option<usize>,
    open_think: Option<usize>,
    tool_blocks: HashMap<usize, usize>,
    closed: HashSet<usize>,
    usage: Usage,
    finished: bool,
    finish_reason_seen: bool,
    msg_id: String,
    model: String,
}

impl OpenAiStreamDecoder {
    pub fn new() -> Self {
        Self {
            started: false,
            next_index: 0,
            open_text: None,
            open_think: None,
            tool_blocks: HashMap::new(),
            closed: HashSet::new(),
            usage: Usage::default(),
            finished: false,
            finish_reason_seen: false,
            msg_id: String::new(),
            model: String::new(),
        }
    }

    fn ensure_started(&mut self, out: &mut Vec<StreamEvent>) {
        if !self.started {
            self.started = true;
            let id = if self.msg_id.is_empty() {
                "chatcmpl-stream".into()
            } else {
                self.msg_id.clone()
            };
            let model = if self.model.is_empty() {
                "".into()
            } else {
                self.model.clone()
            };
            out.push(StreamEvent::MessageStart { id, model });
        }
    }

    fn close_block(&mut self, index: usize, out: &mut Vec<StreamEvent>) {
        if self.closed.insert(index) {
            out.push(StreamEvent::BlockStop { index });
        }
        if self.open_text == Some(index) {
            self.open_text = None;
        }
        if self.open_think == Some(index) {
            self.open_think = None;
        }
    }

    fn close_non_tool(&mut self, out: &mut Vec<StreamEvent>) {
        if let Some(idx) = self.open_text {
            self.close_block(idx, out);
        }
        if let Some(idx) = self.open_think {
            self.close_block(idx, out);
        }
    }

    fn close_all_blocks(&mut self, out: &mut Vec<StreamEvent>) {
        self.close_non_tool(out);
        let mut tool_indices: Vec<usize> = self.tool_blocks.values().copied().collect();
        tool_indices.sort_unstable();
        for idx in tool_indices {
            self.close_block(idx, out);
        }
    }

    pub fn push_data(&mut self, data: &str) -> Vec<StreamEvent> {
        let trimmed = data.trim();
        if trimmed == "[DONE]" {
            return self.finish();
        }
        match serde_json::from_str::<Value>(trimmed) {
            Ok(value) => self.push_value(value),
            Err(_) => Vec::new(),
        }
    }

    /// Feeds one already-parsed JSON event, avoiding a second JSON parse in
    /// same-protocol passthrough streams.
    pub fn push_value(&mut self, value: Value) -> Vec<StreamEvent> {
        if self.finished {
            return Vec::new();
        }

        if let Some(id) = value.get("id").and_then(Value::as_str) {
            if !id.is_empty() {
                self.msg_id = id.to_string();
            }
        }
        if let Some(m) = value.get("model").and_then(Value::as_str) {
            if !m.is_empty() {
                self.model = m.to_string();
            }
        }

        let mut out = Vec::new();
        if let Some(u) = Usage::from_value(&value) {
            merge_usage(&mut self.usage, u);
        }

        if let Some(err) = value.get("error").filter(|e| !e.is_null()) {
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("upstream error");
            out.push(StreamEvent::Error {
                message: msg.to_string(),
            });
            out.extend(self.finish());
            return out;
        }

        let Some(choice) = value
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
        else {
            // Pure trailing usage chunk (sent after finish_reason with include_usage).
            if self.usage.prompt_tokens > 0
                || self.usage.completion_tokens > 0
                || self.usage.total_tokens > 0
            {
                self.ensure_started(&mut out);
                out.push(StreamEvent::MessageDelta {
                    stop_reason: None,
                    usage: Some(self.usage),
                });
            }
            return out;
        };

        self.ensure_started(&mut out);

        if let Some(delta) = choice.get("delta").and_then(Value::as_object) {
            let reasoning_delta = delta
                .get("reasoning_content")
                .and_then(Value::as_str)
                .or_else(|| delta.get("reasoning").and_then(Value::as_str));
            if let Some(r) = reasoning_delta {
                if !r.is_empty() {
                    if let Some(t) = self.open_text {
                        self.close_block(t, &mut out);
                    }
                    let idx = match self.open_think {
                        Some(i) => i,
                        None => {
                            let i = self.next_index;
                            self.next_index += 1;
                            self.open_think = Some(i);
                            out.push(StreamEvent::BlockStart {
                                index: i,
                                kind: BlockKind::Thinking,
                            });
                            i
                        }
                    };
                    out.push(StreamEvent::ThinkingDelta {
                        index: idx,
                        text: r.to_string(),
                    });
                }
            }

            let text = delta.get("content").map(plain_text_of).unwrap_or_default();
            if !text.is_empty() {
                if let Some(t) = self.open_think {
                    self.close_block(t, &mut out);
                }
                let idx = match self.open_text {
                    Some(i) => i,
                    None => {
                        let i = self.next_index;
                        self.next_index += 1;
                        self.open_text = Some(i);
                        out.push(StreamEvent::BlockStart {
                            index: i,
                            kind: BlockKind::Text,
                        });
                        i
                    }
                };
                out.push(StreamEvent::TextDelta { index: idx, text });
            }

            if let Some(tcs) = delta.get("tool_calls").and_then(Value::as_array) {
                if !tcs.is_empty() {
                    self.close_non_tool(&mut out);
                }
                for (pos, tc) in tcs.iter().enumerate() {
                    let openai_idx = tc
                        .get("index")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize)
                        .unwrap_or(pos);
                    let ir_idx = match self.tool_blocks.get(&openai_idx) {
                        Some(&i) => i,
                        None => {
                            let i = self.next_index;
                            self.next_index += 1;
                            self.tool_blocks.insert(openai_idx, i);
                            let id = tc
                                .get("id")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                                .unwrap_or_else(|| fallback_tool_id(openai_idx));
                            let name = tc
                                .get("function")
                                .and_then(|f| f.get("name"))
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            out.push(StreamEvent::BlockStart {
                                index: i,
                                kind: BlockKind::ToolUse { id, name },
                            });
                            i
                        }
                    };
                    let args = tc
                        .get("function")
                        .and_then(|f| f.get("arguments"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !args.is_empty() {
                        out.push(StreamEvent::ToolArgsDelta {
                            index: ir_idx,
                            json: args.to_string(),
                        });
                    }
                }
            }
        }

        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.close_all_blocks(&mut out);
            let fr = map_finish_reason(Some(reason), !self.tool_blocks.is_empty());
            self.finish_reason_seen = true;
            out.push(StreamEvent::MessageDelta {
                stop_reason: Some(fr),
                usage: if self.usage.total_tokens > 0 {
                    Some(self.usage)
                } else {
                    None
                },
            });
            // MessageStop is intentionally deferred until [DONE] or EOF so
            // trailing usage chunks are captured by encoders.
        }

        out
    }

    pub fn finish(&mut self) -> Vec<StreamEvent> {
        if self.finished {
            return Vec::new();
        }
        self.finished = true;
        let mut out = Vec::new();
        self.ensure_started(&mut out);
        self.close_all_blocks(&mut out);
        if !self.finish_reason_seen {
            let fr = if self.tool_blocks.is_empty() {
                FinishReason::Stop
            } else {
                FinishReason::ToolCalls
            };
            out.push(StreamEvent::MessageDelta {
                stop_reason: Some(fr),
                usage: if self.usage.total_tokens > 0 {
                    Some(self.usage)
                } else {
                    None
                },
            });
        }
        out.push(StreamEvent::MessageStop);
        out
    }
}

impl Default for OpenAiStreamDecoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Stateful encoder from IR stream events to OpenAI Chat SSE frames.
pub struct OpenAiChatStreamEncoder {
    options: StreamEncodeOptions,
    id: String,
    started: bool,
    tool_indices: HashMap<usize, usize>,
    next_tool_index: usize,
    finish_sent: bool,
    done_sent: bool,
    pending_usage: Option<Usage>,
}

impl OpenAiChatStreamEncoder {
    pub fn new(options: StreamEncodeOptions) -> Self {
        Self {
            options,
            id: format!("chatcmpl-{:016x}", chrono_like_now() as u64),
            started: false,
            tool_indices: HashMap::new(),
            next_tool_index: 0,
            finish_sent: false,
            done_sent: false,
            pending_usage: None,
        }
    }

    fn chunk(&self, delta: Value, finish: Option<&str>) -> String {
        sse_frame(
            None,
            &json!({
                "id": self.id,
                "object": "chat.completion.chunk",
                "created": chrono_like_now(),
                "model": self.options.model,
                "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }],
            }),
        )
    }

    fn ensure_started(&mut self, out: &mut Vec<String>) {
        if !self.started {
            self.started = true;
            out.push(self.chunk(json!({ "role": "assistant", "content": "" }), None));
        }
    }

    pub fn push(&mut self, event: &StreamEvent) -> Vec<String> {
        let mut out = Vec::new();
        if self.done_sent {
            return out;
        }
        match event {
            StreamEvent::MessageStart { id, .. } => {
                if !id.is_empty() {
                    self.id = id.clone();
                }
                self.ensure_started(&mut out);
            }
            StreamEvent::TextDelta { text, .. } => {
                self.ensure_started(&mut out);
                out.push(self.chunk(json!({ "content": text }), None));
            }
            StreamEvent::ThinkingDelta { text, .. } => {
                self.ensure_started(&mut out);
                out.push(self.chunk(json!({ "reasoning_content": text }), None));
            }
            StreamEvent::BlockStart { index, kind } => {
                if let BlockKind::ToolUse { id, name } = kind {
                    self.ensure_started(&mut out);
                    let tool_idx = self.next_tool_index;
                    self.next_tool_index += 1;
                    self.tool_indices.insert(*index, tool_idx);
                    out.push(self.chunk(
                        json!({
                            "tool_calls": [{
                                "index": tool_idx,
                                "id": id,
                                "type": "function",
                                "function": { "name": name, "arguments": "" }
                            }]
                        }),
                        None,
                    ));
                }
            }
            StreamEvent::ToolArgsDelta { index, json: args } => {
                self.ensure_started(&mut out);
                let tool_idx = match self.tool_indices.get(index) {
                    Some(&t) => t,
                    None => {
                        let t = self.next_tool_index;
                        self.next_tool_index += 1;
                        self.tool_indices.insert(*index, t);
                        t
                    }
                };
                out.push(self.chunk(
                    json!({
                        "tool_calls": [{ "index": tool_idx, "function": { "arguments": args } }]
                    }),
                    None,
                ));
            }
            StreamEvent::BlockStop { .. } => {}
            StreamEvent::MessageDelta { stop_reason, usage } => {
                if let Some(u) = usage {
                    self.pending_usage = Some(*u);
                }
                if let Some(reason) = stop_reason {
                    self.ensure_started(&mut out);
                    if !self.finish_sent {
                        self.finish_sent = true;
                        out.push(self.chunk(json!({}), Some(finish_to_openai(*reason))));
                    }
                }
            }
            StreamEvent::MessageStop => {
                out.extend(self.finish());
            }
            StreamEvent::Error { message } => {
                out.push(sse_frame(
                    None,
                    &crate::ir::openai_error_body(message, "server_error", "upstream_error"),
                ));
                self.done_sent = true;
                out.push("data: [DONE]\n\n".to_string());
            }
        }
        out
    }

    pub fn finish(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        if self.done_sent {
            return out;
        }
        self.ensure_started(&mut out);
        if !self.finish_sent {
            self.finish_sent = true;
            let reason = if self.tool_indices.is_empty() {
                "stop"
            } else {
                "tool_calls"
            };
            out.push(self.chunk(json!({}), Some(reason)));
        }
        if let Some(u) = self.pending_usage.take() {
            if u.prompt_tokens > 0 || u.completion_tokens > 0 || u.total_tokens > 0 {
                out.push(sse_frame(
                    None,
                    &json!({
                        "id": self.id,
                        "object": "chat.completion.chunk",
                        "created": chrono_like_now(),
                        "model": self.options.model,
                        "choices": [],
                        "usage": usage_json(&u),
                    }),
                ));
            }
        }
        self.done_sent = true;
        out.push("data: [DONE]\n\n".to_string());
        out
    }
}
