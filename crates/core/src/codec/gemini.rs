//! Google Gemini (`generateContent` / `streamGenerateContent`) wire codec.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

use super::{merge_usage, sse_frame, CodecError, StreamEncodeOptions};
use crate::ir::{
    fallback_tool_id, guess_image_media_type, normalize_effort, BlockKind, ContentBlock,
    FinishReason, ImageBlock, ImageSource, Message, ReasoningConfig, Request, Response, Role,
    StreamEvent, ToolCall, ToolSpec, Usage,
};

pub fn decode_request(body: &Value, model_override: Option<&str>) -> Result<Request, CodecError> {
    let obj = body
        .as_object()
        .ok_or_else(|| CodecError::msg("Gemini request body must be an object"))?;

    let model = model_override
        .map(str::to_string)
        .or_else(|| obj.get("model").and_then(Value::as_str).map(str::to_string))
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            CodecError::msg("Gemini model must be specified in path or `model` field")
        })?;

    let mut system = Vec::new();
    if let Some(si) = obj
        .get("systemInstruction")
        .or_else(|| obj.get("system_instruction"))
    {
        let text = parts_text(si.get("parts").and_then(Value::as_array));
        if !text.is_empty() {
            system.push(text);
        }
    }

    let mut messages: Vec<Message> = Vec::new();
    let mut name_to_call_id: HashMap<String, String> = HashMap::new();
    let mut counter = 0usize;

    if let Some(contents) = obj.get("contents").and_then(Value::as_array) {
        for c in contents {
            let role = match c.get("role").and_then(Value::as_str) {
                Some("model") => Role::Assistant,
                _ => Role::User,
            };
            let mut blocks = Vec::new();
            if let Some(parts) = c.get("parts").and_then(Value::as_array) {
                for part in parts {
                    if let Some(t) = part.get("text").and_then(Value::as_str) {
                        if part
                            .get("thought")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                        {
                            blocks.push(ContentBlock::Thinking {
                                text: t.to_string(),
                                signature: None,
                            });
                        } else if !t.is_empty() {
                            blocks.push(ContentBlock::Text(t.to_string()));
                        }
                        continue;
                    }
                    if let Some(inline) = part.get("inlineData").or_else(|| part.get("inline_data"))
                    {
                        if let (Some(mt), Some(data)) = (
                            inline
                                .get("mimeType")
                                .or_else(|| inline.get("mime_type"))
                                .and_then(Value::as_str),
                            inline.get("data").and_then(Value::as_str),
                        ) {
                            blocks.push(ContentBlock::Image(ImageBlock {
                                source: ImageSource::Base64 {
                                    media_type: mt.to_string(),
                                    data: data.to_string(),
                                },
                                detail: None,
                                cache_control: None,
                            }));
                        }
                        continue;
                    }
                    if let Some(file) = part.get("fileData").or_else(|| part.get("file_data")) {
                        let uri = file
                            .get("fileUri")
                            .or_else(|| file.get("file_uri"))
                            .or_else(|| file.get("uri"))
                            .and_then(Value::as_str)
                            .filter(|u| !u.is_empty());
                        if let Some(url) = uri {
                            let media_type = file
                                .get("mimeType")
                                .or_else(|| file.get("mime_type"))
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            blocks.push(ContentBlock::Image(ImageBlock {
                                source: ImageSource::Url {
                                    url: url.to_string(),
                                    media_type,
                                },
                                detail: None,
                                cache_control: None,
                            }));
                        }
                        continue;
                    }
                    if let Some(fc) = part
                        .get("functionCall")
                        .or_else(|| part.get("function_call"))
                    {
                        let name = fc
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let input = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                        counter += 1;
                        let id = fc
                            .get("id")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(|| {
                                if name.is_empty() {
                                    fallback_tool_id(counter)
                                } else {
                                    format!("{name}_{counter}")
                                }
                            });
                        name_to_call_id.insert(name.clone(), id.clone());
                        blocks.push(ContentBlock::ToolUse { id, name, input });
                        continue;
                    }
                    if let Some(fr) = part
                        .get("functionResponse")
                        .or_else(|| part.get("function_response"))
                    {
                        let name = fr.get("name").and_then(Value::as_str).unwrap_or_default();
                        let tool_use_id = name_to_call_id
                            .get(name)
                            .cloned()
                            .unwrap_or_else(|| name.to_string());
                        let resp_val = fr.get("response").unwrap_or(&Value::Null);
                        let is_error = resp_val.get("error").is_some();
                        let content = match resp_val.get("output").and_then(Value::as_str) {
                            Some(s) => s.to_string(),
                            None => resp_val
                                .get("content")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                                .unwrap_or_else(|| resp_val.to_string()),
                        };
                        blocks.push(ContentBlock::ToolResult {
                            tool_use_id,
                            content,
                            is_error,
                        });
                    }
                }
            }
            if !blocks.is_empty() {
                messages.push(Message { role, blocks });
            }
        }
    }

    let mut tools = Vec::new();
    if let Some(arr) = obj.get("tools").and_then(Value::as_array) {
        for t in arr {
            if let Some(decls) = t
                .get("functionDeclarations")
                .or_else(|| t.get("function_declarations"))
                .and_then(Value::as_array)
            {
                for d in decls {
                    if let Some(name) = d.get("name").and_then(Value::as_str) {
                        tools.push(ToolSpec {
                            name: name.to_string(),
                            description: d
                                .get("description")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            parameters: d
                                .get("parameters")
                                .cloned()
                                .unwrap_or_else(|| json!({"type":"object"})),
                        });
                    }
                }
            }
        }
    }

    let cfg = obj
        .get("generationConfig")
        .or_else(|| obj.get("generation_config"));
    let (temperature, top_p, max_tokens, stop, mut reasoning) = match cfg {
        Some(c) => {
            let stop = c
                .get("stopSequences")
                .or_else(|| c.get("stop_sequences"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            (
                c.get("temperature").and_then(Value::as_f64),
                c.get("topP")
                    .or_else(|| c.get("top_p"))
                    .and_then(Value::as_f64),
                c.get("maxOutputTokens")
                    .or_else(|| c.get("max_output_tokens"))
                    .and_then(Value::as_u64),
                stop,
                ReasoningConfig::default(),
            )
        }
        None => (None, None, None, Vec::new(), ReasoningConfig::default()),
    };
    if let Some(tc) = cfg.and_then(|c| c.get("thinkingConfig").or_else(|| c.get("thinking_config")))
    {
        reasoning.budget_tokens = tc
            .get("thinkingBudget")
            .or_else(|| tc.get("thinking_budget"))
            .and_then(Value::as_u64);
        reasoning.include_thoughts = tc
            .get("includeThoughts")
            .or_else(|| tc.get("include_thoughts"))
            .and_then(Value::as_bool);
        if let Some(level) = tc
            .get("thinkingLevel")
            .or_else(|| tc.get("thinking_level"))
            .and_then(Value::as_str)
        {
            reasoning.effort =
                Some(normalize_effort(level).unwrap_or_else(|| level.to_ascii_lowercase()));
        }
    }
    let reasoning = (!reasoning.is_empty()).then_some(reasoning);

    Ok(Request {
        model,
        system,
        messages,
        tools,
        tool_choice: obj
            .get("toolConfig")
            .and_then(|tc| tc.get("functionCallingConfig"))
            .and_then(|fc| fc.get("mode"))
            .and_then(Value::as_str)
            .map(|m| Value::String(m.to_string())),
        temperature,
        top_p,
        max_tokens,
        stop,
        stream: false,
        reasoning,
        prompt_cache_key: None,
        prompt_cache_retention: None,
        cache_control_requested: false,
        extra: Default::default(),
    })
}

fn parts_text(parts: Option<&Vec<Value>>) -> String {
    parts
        .map(|arr| {
            arr.iter()
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

pub fn encode_request(req: &Request) -> Value {
    let mut id_to_name: HashMap<&str, &str> = HashMap::new();
    for m in &req.messages {
        for b in &m.blocks {
            if let ContentBlock::ToolUse { id, name, .. } = b {
                id_to_name.insert(id.as_str(), name.as_str());
            }
        }
    }

    let mut contents: Vec<Value> = Vec::new();
    let mut grouped: Vec<(&'static str, Vec<Value>)> = Vec::new();

    for m in &req.messages {
        if matches!(m.role, Role::System | Role::Developer) {
            continue;
        }
        let role = match m.role {
            Role::Assistant => "model",
            _ => "user",
        };
        let mut parts: Vec<Value> = Vec::new();
        for b in &m.blocks {
            match b {
                ContentBlock::Text(t) if !t.is_empty() => parts.push(json!({ "text": t })),
                ContentBlock::Thinking { text, .. } if !text.is_empty() => {
                    parts.push(json!({ "text": text, "thought": true }));
                }
                ContentBlock::Image(image) => match &image.source {
                    ImageSource::Base64 { media_type, data } => {
                        parts.push(json!({
                            "inlineData": { "mimeType": media_type, "data": data }
                        }));
                    }
                    ImageSource::Url { url, media_type } => {
                        let mime = media_type
                            .as_deref()
                            .unwrap_or_else(|| guess_image_media_type(url));
                        parts.push(json!({
                            "fileData": { "mimeType": mime, "fileUri": url }
                        }));
                    }
                },
                ContentBlock::ToolUse { name, input, .. } => {
                    parts.push(json!({ "functionCall": { "name": name, "args": input } }));
                }
                ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    ..
                } => {
                    let name = id_to_name
                        .get(tool_use_id.as_str())
                        .copied()
                        .unwrap_or(tool_use_id.as_str());
                    parts.push(json!({
                        "functionResponse": {
                            "name": name,
                            "response": { "output": content }
                        }
                    }));
                }
                _ => {}
            }
        }
        if parts.is_empty() {
            continue;
        }
        if let Some((last_role, last_parts)) = grouped.last_mut() {
            if *last_role == role {
                last_parts.extend(parts);
                continue;
            }
        }
        grouped.push((role, parts));
    }

    for (role, parts) in grouped {
        contents.push(json!({ "role": role, "parts": parts }));
    }

    let mut obj = json!({ "contents": contents });

    let sys = req.system.join("\n\n");
    if !sys.is_empty() {
        obj["systemInstruction"] = json!({ "parts": [{ "text": sys }] });
    }

    if !req.tools.is_empty() {
        let decls: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                let mut d = json!({
                    "name": t.name,
                    "parameters": if t.parameters.is_null() { json!({"type":"object"}) } else { t.parameters.clone() },
                });
                if let Some(desc) = &t.description {
                    d["description"] = Value::String(desc.clone());
                }
                d
            })
            .collect();
        obj["tools"] = json!([{ "functionDeclarations": decls }]);
    }

    let mut cfg = json!({});
    if let Some(t) = req.temperature {
        cfg["temperature"] = json!(t);
    }
    if let Some(p) = req.top_p {
        cfg["topP"] = json!(p);
    }
    if let Some(max) = req.max_tokens {
        cfg["maxOutputTokens"] = json!(max);
    }
    if !req.stop.is_empty() {
        cfg["stopSequences"] = Value::Array(req.stop.iter().cloned().map(Value::String).collect());
    }
    if let Some(reasoning) = &req.reasoning {
        let mut thinking = Map::new();
        if let Some(budget) = reasoning.effective_budget() {
            thinking.insert("thinkingBudget".to_string(), json!(budget));
        }
        if reasoning.include_thoughts == Some(true) || reasoning.summary.is_some() {
            thinking.insert("includeThoughts".to_string(), json!(true));
        }
        if !thinking.is_empty() {
            cfg["thinkingConfig"] = Value::Object(thinking);
        }
    }
    if cfg.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
        obj["generationConfig"] = cfg;
    }

    if let Some(mode) = gemini_tool_mode(req.tool_choice.as_ref()) {
        obj["toolConfig"] = json!({ "functionCallingConfig": { "mode": mode } });
    }

    obj
}

fn gemini_tool_mode(choice: Option<&Value>) -> Option<&'static str> {
    let c = choice?;
    match c.as_str() {
        Some("auto") | Some("AUTO") => return Some("AUTO"),
        Some("required") | Some("any") | Some("ANY") => return Some("ANY"),
        Some("none") | Some("NONE") => return Some("NONE"),
        _ => {}
    }
    match c.get("type").and_then(Value::as_str) {
        Some("function") | Some("tool") => Some("ANY"),
        _ => None,
    }
}

fn map_gemini_finish(raw: Option<&str>, saw_tool: bool) -> FinishReason {
    match raw {
        Some("MAX_TOKENS") => FinishReason::Length,
        Some("SAFETY") | Some("RECITATION") | Some("BLOCKLIST") | Some("PROHIBITED_CONTENT") => {
            FinishReason::ContentFilter
        }
        _ => {
            if saw_tool {
                FinishReason::ToolCalls
            } else {
                FinishReason::Stop
            }
        }
    }
}

pub(crate) fn usage_from_metadata(body: &Value) -> Usage {
    let meta = body
        .get("usageMetadata")
        .or_else(|| body.get("usage_metadata"))
        .unwrap_or(&Value::Null);
    let prompt = meta
        .get("promptTokenCount")
        .or_else(|| meta.get("prompt_token_count"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let completion = meta
        .get("candidatesTokenCount")
        .or_else(|| meta.get("candidates_token_count"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total = meta
        .get("totalTokenCount")
        .or_else(|| meta.get("total_token_count"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_read = meta
        .get("cachedContentTokenCount")
        .or_else(|| meta.get("cached_content_token_count"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Usage::new(prompt, completion, total).with_cache(cache_read, 0)
}

fn usage_metadata_json(usage: &Usage) -> Value {
    let mut out = json!({
        "promptTokenCount": usage.prompt_tokens,
        "candidatesTokenCount": usage.completion_tokens,
        "totalTokenCount": usage.total_tokens.max(usage.prompt_tokens + usage.completion_tokens),
    });
    if usage.cache_read_tokens > 0 {
        out["cachedContentTokenCount"] = json!(usage.cache_read_tokens);
    }
    out
}

pub fn decode_response(body: &Value) -> Result<Response, CodecError> {
    if let Some(err) = body.get("error") {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Gemini upstream error");
        return Err(CodecError::msg(msg.to_string()));
    }
    let candidate = body
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .ok_or_else(|| CodecError::msg("Gemini response missing `candidates`"))?;

    let mut text = String::new();
    let mut thinking = Vec::new();
    let mut tool_calls = Vec::new();

    if let Some(parts) = candidate
        .pointer("/content/parts")
        .and_then(Value::as_array)
    {
        for (idx, part) in parts.iter().enumerate() {
            if let Some(t) = part.get("text").and_then(Value::as_str) {
                if part
                    .get("thought")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    if !t.is_empty() {
                        thinking.push(t.to_string());
                    }
                } else {
                    text.push_str(t);
                }
            }
            if let Some(fc) = part
                .get("functionCall")
                .or_else(|| part.get("function_call"))
            {
                tool_calls.push(ToolCall {
                    id: fc
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| fallback_tool_id(idx)),
                    name: fc
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    input: fc.get("args").cloned().unwrap_or_else(|| json!({})),
                });
            }
        }
    }

    let saw_tool = !tool_calls.is_empty();
    let stop_reason = map_gemini_finish(
        candidate
            .get("finishReason")
            .or_else(|| candidate.get("finish_reason"))
            .and_then(Value::as_str),
        saw_tool,
    );

    Ok(Response {
        id: format!("gem-{}", fallback_tool_id(1)),
        model: body
            .get("modelVersion")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        text,
        thinking,
        tool_calls,
        stop_reason,
        usage: usage_from_metadata(body),
    })
}

pub fn encode_response(resp: &Response, requested_model: &str) -> Value {
    let _ = requested_model; // Gemini responses carry `modelVersion` at root, optional.
    let mut parts: Vec<Value> = Vec::new();
    for t in &resp.thinking {
        if !t.is_empty() {
            parts.push(json!({ "text": t, "thought": true }));
        }
    }
    if !resp.text.is_empty() {
        parts.push(json!({ "text": resp.text }));
    }
    for tc in &resp.tool_calls {
        parts.push(json!({ "functionCall": { "name": tc.name, "args": tc.input } }));
    }

    let finish = match resp.stop_reason {
        FinishReason::Length => "MAX_TOKENS",
        FinishReason::ContentFilter => "SAFETY",
        _ => "STOP",
    };

    json!({
        "candidates": [{
            "content": { "role": "model", "parts": parts },
            "finishReason": finish,
            "index": 0,
        }],
        "usageMetadata": usage_metadata_json(&resp.usage),
        "modelVersion": resp.model,
    })
}

/// Stateful decoder for Gemini streaming chunks (each `data:` is one response JSON).
pub struct GeminiStreamDecoder {
    started: bool,
    next_index: usize,
    open_text: Option<usize>,
    open_think: Option<usize>,
    closed: HashSet<usize>,
    saw_tool: bool,
    usage: Usage,
    finish_emitted: bool,
    stop_emitted: bool,
}

impl GeminiStreamDecoder {
    pub fn new() -> Self {
        Self {
            started: false,
            next_index: 0,
            open_text: None,
            open_think: None,
            closed: HashSet::new(),
            saw_tool: false,
            usage: Usage::default(),
            finish_emitted: false,
            stop_emitted: false,
        }
    }

    fn close_block(&mut self, idx: usize, out: &mut Vec<StreamEvent>) {
        if self.closed.insert(idx) {
            out.push(StreamEvent::BlockStop { index: idx });
        }
        if self.open_text == Some(idx) {
            self.open_text = None;
        }
        if self.open_think == Some(idx) {
            self.open_think = None;
        }
    }

    fn close_open(&mut self, out: &mut Vec<StreamEvent>) {
        if let Some(i) = self.open_text {
            self.close_block(i, out);
        }
        if let Some(i) = self.open_think {
            self.close_block(i, out);
        }
    }

    pub fn push_data(&mut self, data: &str) -> Vec<StreamEvent> {
        let Ok(value) = serde_json::from_str::<Value>(data.trim()) else {
            return Vec::new();
        };
        let mut out = Vec::new();

        if value.get("error").is_some() {
            let msg = value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("Gemini stream error");
            out.push(StreamEvent::Error {
                message: msg.to_string(),
            });
            return out;
        }

        if value.get("usageMetadata").is_some() || value.get("usage_metadata").is_some() {
            let u = usage_from_metadata(&value);
            merge_usage(&mut self.usage, u);
        }

        let candidate = value
            .get("candidates")
            .and_then(Value::as_array)
            .and_then(|a| a.first());

        if let Some(cand) = candidate {
            if !self.started {
                self.started = true;
                out.push(StreamEvent::MessageStart {
                    id: "gem-stream".into(),
                    model: String::new(),
                });
            }

            if let Some(parts) = cand.pointer("/content/parts").and_then(Value::as_array) {
                for (idx, part) in parts.iter().enumerate() {
                    if let Some(t) = part.get("text").and_then(Value::as_str) {
                        if t.is_empty() {
                            continue;
                        }
                        if part
                            .get("thought")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                        {
                            if let Some(o) = self.open_text {
                                self.close_block(o, &mut out);
                            }
                            let bidx = match self.open_think {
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
                                index: bidx,
                                text: t.to_string(),
                            });
                        } else {
                            if let Some(o) = self.open_think {
                                self.close_block(o, &mut out);
                            }
                            let bidx = match self.open_text {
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
                            out.push(StreamEvent::TextDelta {
                                index: bidx,
                                text: t.to_string(),
                            });
                        }
                    }

                    if let Some(fc) = part
                        .get("functionCall")
                        .or_else(|| part.get("function_call"))
                    {
                        self.close_open(&mut out);
                        self.saw_tool = true;
                        let bidx = self.next_index;
                        self.next_index += 1;
                        let name = fc
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let id = fc
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or_else(|| fallback_tool_id(idx));
                        out.push(StreamEvent::BlockStart {
                            index: bidx,
                            kind: BlockKind::ToolUse { id, name },
                        });
                        out.push(StreamEvent::ToolArgsDelta {
                            index: bidx,
                            json: fc
                                .get("args")
                                .cloned()
                                .unwrap_or_else(|| json!({}))
                                .to_string(),
                        });
                        self.closed.insert(bidx);
                        out.push(StreamEvent::BlockStop { index: bidx });
                    }
                }
            }

            if let Some(reason_str) = cand
                .get("finishReason")
                .or_else(|| cand.get("finish_reason"))
                .and_then(Value::as_str)
            {
                self.close_open(&mut out);
                self.finish_emitted = true;
                out.push(StreamEvent::MessageDelta {
                    stop_reason: Some(map_gemini_finish(Some(reason_str), self.saw_tool)),
                    usage: Some(self.usage),
                });
            }
        }

        // Late trailing usage-only chunk after finishReason.
        if self.finish_emitted
            && (value.get("usageMetadata").is_some() || value.get("usage_metadata").is_some())
        {
            out.push(StreamEvent::MessageDelta {
                stop_reason: None,
                usage: Some(self.usage),
            });
        }

        out
    }

    pub fn finish(&mut self) -> Vec<StreamEvent> {
        let mut out = Vec::new();
        if self.stop_emitted {
            return out;
        }
        self.stop_emitted = true;
        if !self.started {
            self.started = true;
            out.push(StreamEvent::MessageStart {
                id: "gem-stream".into(),
                model: String::new(),
            });
        }
        self.close_open(&mut out);
        if !self.finish_emitted {
            self.finish_emitted = true;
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

impl Default for GeminiStreamDecoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Stateful encoder emitting Gemini SSE `data:` frames (no `[DONE]` marker).
pub struct GeminiStreamEncoder {
    open_tools: HashMap<usize, (String, String)>,
    tool_order: Vec<usize>,
    emitted_tools: HashSet<usize>,
    usage: Usage,
    pending_stop: Option<FinishReason>,
    done: bool,
}

impl GeminiStreamEncoder {
    pub fn new(_options: StreamEncodeOptions) -> Self {
        Self {
            open_tools: HashMap::new(),
            tool_order: Vec::new(),
            emitted_tools: HashSet::new(),
            usage: Usage::default(),
            pending_stop: None,
            done: false,
        }
    }

    fn chunk_frame(parts: Vec<Value>, finish: Option<&str>, usage: Option<&Usage>) -> String {
        let mut cand = json!({ "index": 0 });
        if !parts.is_empty() {
            cand["content"] = json!({ "role": "model", "parts": parts });
        }
        if let Some(f) = finish {
            cand["finishReason"] = Value::String(f.to_string());
        }
        let mut payload = json!({ "candidates": [cand] });
        if let Some(u) = usage {
            payload["usageMetadata"] = usage_metadata_json(u);
        }
        sse_frame(None, &payload)
    }

    fn flush_tool(&mut self, index: usize) -> Option<String> {
        if !self.emitted_tools.insert(index) {
            return None;
        }
        let (name, args_raw) = self.open_tools.get(&index)?;
        let args = serde_json::from_str::<Value>(args_raw).unwrap_or_else(|_| json!({}));
        Some(Self::chunk_frame(
            vec![json!({ "functionCall": { "name": name, "args": args } })],
            None,
            None,
        ))
    }

    pub fn push(&mut self, event: &StreamEvent) -> Vec<String> {
        let mut out = Vec::new();
        if self.done {
            return out;
        }
        match event {
            StreamEvent::TextDelta { text, .. } if !text.is_empty() => {
                out.push(Self::chunk_frame(vec![json!({ "text": text })], None, None));
            }
            StreamEvent::ThinkingDelta { text, .. } if !text.is_empty() => {
                out.push(Self::chunk_frame(
                    vec![json!({ "text": text, "thought": true })],
                    None,
                    None,
                ));
            }
            StreamEvent::BlockStart {
                index,
                kind: BlockKind::ToolUse { name, .. },
            } => {
                self.open_tools
                    .insert(*index, (name.clone(), String::new()));
                self.tool_order.push(*index);
            }
            StreamEvent::ToolArgsDelta { index, json: args } => {
                if let Some(entry) = self.open_tools.get_mut(index) {
                    entry.1.push_str(args);
                }
            }
            StreamEvent::BlockStop { index } => {
                if let Some(frame) = self.flush_tool(*index) {
                    out.push(frame);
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
                out.push(sse_frame(
                    None,
                    &json!({ "error": { "code": 500, "message": message, "status": "INTERNAL" } }),
                ));
                self.done = true;
            }
            _ => {}
        }
        out
    }

    pub fn finish(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        if self.done {
            return out;
        }
        self.done = true;
        for idx in self.tool_order.clone() {
            if let Some(frame) = self.flush_tool(idx) {
                out.push(frame);
            }
        }
        let finish_str = match self.pending_stop.unwrap_or(FinishReason::Stop) {
            FinishReason::Length => "MAX_TOKENS",
            FinishReason::ContentFilter => "SAFETY",
            _ => "STOP",
        };
        let usage = if self.usage.prompt_tokens > 0 || self.usage.completion_tokens > 0 {
            Some(&self.usage)
        } else {
            None
        };
        out.push(Self::chunk_frame(Vec::new(), Some(finish_str), usage));
        out
    }
}
