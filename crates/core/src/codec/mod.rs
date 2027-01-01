//! Conversion between the protocol-agnostic IR and the four wire protocols.

pub mod anthropic;
pub mod gemini;
pub mod openai_chat;
pub mod responses;

use serde_json::Value;
use thiserror::Error;

use crate::ir::{openai_error_body, Request, Response, StreamEvent, Usage};
use crate::protocol::Protocol;

#[derive(Debug, Error)]
#[error("{0}")]
pub struct CodecError(pub String);

impl CodecError {
    pub fn msg(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

/// Options controlling stream encoding.
#[derive(Debug, Clone)]
pub struct StreamEncodeOptions {
    /// Model name presented back to the client (the caller's requested name).
    pub model: String,
}

/// Decodes an inbound request body into the IR.
pub fn decode_request(
    protocol: Protocol,
    body: &Value,
    model_override: Option<&str>,
) -> Result<Request, CodecError> {
    let mut req = match protocol {
        Protocol::OpenAi => openai_chat::decode_request(body)?,
        Protocol::Anthropic => anthropic::decode_request(body)?,
        Protocol::Gemini => gemini::decode_request(body, model_override)?,
        Protocol::Responses => responses::decode_request(body)?,
    };
    if let Some(m) = model_override.filter(|s| !s.trim().is_empty()) {
        req.model = m.trim().to_string();
    }
    Ok(req)
}

/// Encodes an IR request for a specific upstream protocol.
pub fn encode_request(protocol: Protocol, req: &Request) -> Value {
    match protocol {
        Protocol::OpenAi => openai_chat::encode_request(req),
        Protocol::Anthropic => anthropic::encode_request(req),
        Protocol::Gemini => gemini::encode_request(req),
        Protocol::Responses => responses::encode_request(req),
    }
}

/// Decodes a non-stream upstream response body into IR.
pub fn decode_response(protocol: Protocol, body: &Value) -> Result<Response, CodecError> {
    match protocol {
        Protocol::OpenAi => openai_chat::decode_response(body),
        Protocol::Anthropic => anthropic::decode_response(body),
        Protocol::Gemini => gemini::decode_response(body),
        Protocol::Responses => responses::decode_response(body),
    }
}

/// Encodes an IR non-stream response in the client's inbound protocol format.
pub fn encode_response(protocol: Protocol, resp: &Response, requested_model: &str) -> Value {
    match protocol {
        Protocol::OpenAi => openai_chat::encode_response(resp, requested_model),
        Protocol::Anthropic => anthropic::encode_response(resp, requested_model),
        Protocol::Gemini => gemini::encode_response(resp, requested_model),
        Protocol::Responses => responses::encode_response(resp, requested_model),
    }
}

/// Extracts normalized usage from a non-stream response body of any protocol.
pub fn response_usage(protocol: Protocol, body: &Value) -> Usage {
    match protocol {
        Protocol::OpenAi => Usage::from_value(body).unwrap_or_default(),
        Protocol::Responses => responses::usage_from_responses(body),
        Protocol::Anthropic => {
            anthropic::usage_from_anthropic(body.get("usage").unwrap_or(&Value::Null))
        }
        Protocol::Gemini => gemini::usage_from_metadata(body),
    }
}

/// Formats an error body in the client's inbound protocol.
pub fn encode_error(protocol: Protocol, status: u16, message: &str) -> Value {
    match protocol {
        Protocol::OpenAi | Protocol::Responses => {
            openai_error_body(message, "server_error", &format!("http_{status}"))
        }
        Protocol::Anthropic => {
            let kind = match status {
                400 => "invalid_request_error",
                401 => "authentication_error",
                403 => "permission_error",
                404 => "not_found_error",
                429 => "rate_limit_error",
                500..=599 => "api_error",
                _ => "invalid_request_error",
            };
            serde_json::json!({
                "type": "error",
                "error": { "type": kind, "message": message }
            })
        }
        Protocol::Gemini => {
            let status_str = match status {
                400 | 422 => "INVALID_ARGUMENT",
                401 | 403 => "PERMISSION_DENIED",
                404 => "NOT_FOUND",
                409 => "ABORTED",
                429 => "RESOURCE_EXHAUSTED",
                499 => "CANCELLED",
                500 => "INTERNAL",
                501 => "UNIMPLEMENTED",
                502 | 503 => "UNAVAILABLE",
                504 => "DEADLINE_EXCEEDED",
                _ => "UNKNOWN",
            };
            serde_json::json!({
                "error": { "code": status, "message": message, "status": status_str }
            })
        }
    }
}

/// Merges user-defined extra body fields into an outgoing JSON request body.
///
/// Existing top-level fields are preserved unless the extra key starts with
/// `!`, which forces an override. Non-object bodies are left untouched.
pub fn apply_extra_body(body: &mut Value, extra: &std::collections::HashMap<String, Value>) {
    let Some(map) = body.as_object_mut() else {
        return;
    };
    for (raw_key, value) in extra {
        if let Some(key) = raw_key.strip_prefix('!') {
            map.insert(key.to_string(), value.clone());
        } else if !map.contains_key(raw_key) {
            map.insert(raw_key.clone(), value.clone());
        }
    }
}

/// Extracts human-readable error text from an upstream error body (any protocol).
pub fn extract_upstream_error_message(raw: &[u8]) -> String {
    let fallback = || {
        String::from_utf8_lossy(raw)
            .chars()
            .take(240)
            .collect::<String>()
    };
    let Ok(value) = serde_json::from_slice::<Value>(raw) else {
        return fallback();
    };
    let msg = value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| value.get("message").and_then(Value::as_str))
        .or_else(|| value.pointer("/error").and_then(Value::as_str));
    match msg {
        Some(m) if !m.is_empty() => m.chars().take(400).collect(),
        _ => fallback(),
    }
}

/// Stateful stream decoder enum for upstream protocols.
pub enum StreamDecoder {
    OpenAi(openai_chat::OpenAiStreamDecoder),
    Anthropic(anthropic::AnthropicStreamDecoder),
    Gemini(gemini::GeminiStreamDecoder),
    Responses(responses::ResponsesStreamDecoder),
}

impl StreamDecoder {
    pub fn for_protocol(protocol: Protocol) -> Self {
        match protocol {
            Protocol::OpenAi => Self::OpenAi(openai_chat::OpenAiStreamDecoder::new()),
            Protocol::Anthropic => Self::Anthropic(anthropic::AnthropicStreamDecoder::new()),
            Protocol::Gemini => Self::Gemini(gemini::GeminiStreamDecoder::new()),
            Protocol::Responses => Self::Responses(responses::ResponsesStreamDecoder::new()),
        }
    }

    /// Feeds one SSE `data:` payload (without the `data:` prefix).
    pub fn push_data(&mut self, data: &str) -> Vec<StreamEvent> {
        match self {
            Self::OpenAi(d) => d.push_data(data),
            Self::Anthropic(d) => d.push_data(data),
            Self::Gemini(d) => d.push_data(data),
            Self::Responses(d) => d.push_data(data),
        }
    }

    /// Feeds one already-parsed JSON payload when the protocol decoder supports
    /// it (OpenAI Chat). Returns the payload back for other protocols.
    pub fn push_value(&mut self, value: Value) -> Result<Vec<StreamEvent>, Value> {
        match self {
            Self::OpenAi(d) => Ok(d.push_value(value)),
            _ => Err(value),
        }
    }

    /// Flushes any events remaining at end-of-stream.
    pub fn finish(&mut self) -> Vec<StreamEvent> {
        match self {
            Self::OpenAi(d) => d.finish(),
            Self::Anthropic(d) => d.finish(),
            Self::Gemini(d) => d.finish(),
            Self::Responses(d) => d.finish(),
        }
    }
}

/// Stateful stream encoder enum for client-facing protocols.
pub enum StreamEncoder {
    OpenAi(openai_chat::OpenAiChatStreamEncoder),
    Anthropic(anthropic::AnthropicStreamEncoder),
    Gemini(gemini::GeminiStreamEncoder),
    Responses(responses::ResponsesStreamEncoder),
}

impl StreamEncoder {
    pub fn for_protocol(protocol: Protocol, options: StreamEncodeOptions) -> Self {
        match protocol {
            Protocol::OpenAi => Self::OpenAi(openai_chat::OpenAiChatStreamEncoder::new(options)),
            Protocol::Anthropic => Self::Anthropic(anthropic::AnthropicStreamEncoder::new(options)),
            Protocol::Gemini => Self::Gemini(gemini::GeminiStreamEncoder::new(options)),
            Protocol::Responses => Self::Responses(responses::ResponsesStreamEncoder::new(options)),
        }
    }

    pub fn push(&mut self, event: &StreamEvent) -> Vec<String> {
        match self {
            Self::OpenAi(e) => e.push(event),
            Self::Anthropic(e) => e.push(event),
            Self::Gemini(e) => e.push(event),
            Self::Responses(e) => e.push(event),
        }
    }

    pub fn finish(&mut self) -> Vec<String> {
        match self {
            Self::OpenAi(e) => e.finish(),
            Self::Anthropic(e) => e.finish(),
            Self::Gemini(e) => e.finish(),
            Self::Responses(e) => e.finish(),
        }
    }
}

/// Shared SSE framing helper (`event:` optional, `data:` JSON, blank line).
pub(crate) fn sse_frame(event: Option<&str>, payload: &Value) -> String {
    let data = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
    match event {
        Some(name) => format!("event: {name}\ndata: {data}\n\n"),
        None => format!("data: {data}\n\n"),
    }
}

/// Shared usage merge helper: prefer non-zero newer values over zeros.
pub(crate) fn merge_usage(current: &mut Usage, incoming: Usage) {
    if incoming.prompt_tokens > 0 {
        current.prompt_tokens = incoming.prompt_tokens;
    }
    if incoming.completion_tokens > 0 {
        current.completion_tokens = incoming.completion_tokens;
    }
    if incoming.cache_read_tokens > 0 {
        current.cache_read_tokens = incoming.cache_read_tokens;
    }
    if incoming.cache_write_tokens > 0 {
        current.cache_write_tokens = incoming.cache_write_tokens;
    }
    let total = current.prompt_tokens + current.completion_tokens;
    current.total_tokens = if incoming.total_tokens > 0 {
        incoming.total_tokens.max(total)
    } else {
        total
    };
}
