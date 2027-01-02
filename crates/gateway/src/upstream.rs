use std::convert::Infallible;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agentx_core::codec::{StreamDecoder, StreamEncodeOptions, StreamEncoder};
use agentx_core::ir::{StreamEvent, Usage};
use agentx_core::routing::ProviderTarget;
use agentx_core::Protocol;
use agentx_usage::{HeaderEntry, RequestDiagnostics, SecurityRecord, UsageRecord, UsageStore};
use axum::body::Body;
use axum::http::{header, StatusCode};
use axum::response::Response;
use bytes::Bytes;
use futures_util::StreamExt;
use reqwest::Client;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::io::StreamReader;

use crate::security::SecurityEngine;

/// Timeout for connecting and receiving upstream response headers on streams.
pub const STREAM_HEADER_TIMEOUT: Duration = Duration::from_secs(30);

/// Statuses that justify trying the next key or account in the pool.
pub fn should_failover(status: StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 409 | 425 | 429) || status.is_server_error()
}

pub enum UpstreamFailure {
    /// Network, TLS, timeout or header-timeout failure.
    Transport { message: String, timeout: bool },
    /// Upstream replied with a non-2xx HTTP status.
    Http {
        status: StatusCode,
        body: Bytes,
        headers: Vec<HeaderEntry>,
        /// Unredacted rate-limit / Retry-After headers eligible for relay.
        forward_headers: Vec<HeaderEntry>,
    },
}

impl UpstreamFailure {
    pub fn raw_status(&self) -> u16 {
        match self {
            Self::Transport { .. } => 0,
            Self::Http { status, .. } => status.as_u16(),
        }
    }

    pub fn is_retriable(&self) -> bool {
        match self {
            Self::Transport { .. } => true,
            Self::Http { status, .. } => should_failover(*status),
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Transport { message, .. } => message.clone(),
            Self::Http { status, body, .. } => {
                let msg = agentx_core::codec::extract_upstream_error_message(body);
                format!("upstream HTTP {status}: {msg}")
            }
        }
    }

    pub fn error_message(&self) -> String {
        self.summary()
    }
}

/// Sends an upstream request to an explicit URL with protocol-specific headers.
pub async fn send_upstream(
    client: &Client,
    url: &str,
    headers: &[(String, String)],
    body: &serde_json::Value,
    stream: bool,
    request_timeout: Duration,
) -> Result<reqwest::Response, UpstreamFailure> {
    let mut builder = client
        .post(url)
        .header(
            header::ACCEPT,
            if stream {
                "text/event-stream"
            } else {
                "application/json"
            },
        )
        .header(header::CONTENT_TYPE, "application/json")
        .json(body);

    for (name, value) in headers {
        builder = builder.header(name.as_str(), value.as_str());
    }

    let send_result = if stream {
        tokio::time::timeout(STREAM_HEADER_TIMEOUT, builder.send()).await
    } else {
        tokio::time::timeout(request_timeout, builder.send()).await
    };

    let response = match send_result {
        Ok(Ok(resp)) => resp,
        Ok(Err(err)) => {
            let timeout = err.is_timeout();
            return Err(UpstreamFailure::Transport {
                message: format!("upstream request failed: {err}"),
                timeout,
            });
        }
        Err(_) => {
            let limit = if stream {
                STREAM_HEADER_TIMEOUT
            } else {
                request_timeout
            };
            return Err(UpstreamFailure::Transport {
                message: format!("upstream did not respond within {}s", limit.as_secs()),
                timeout: true,
            });
        }
    };

    if response.status().is_success() {
        return Ok(response);
    }

    let status = response.status();
    let headers = crate::diagnostics::header_entries(response.headers());
    let forward_headers = forwarding_headers(response.headers());
    let body = tokio::time::timeout(Duration::from_secs(10), response.bytes())
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_else(|| {
            Bytes::from_static(b"{\"error\":\"failed to read upstream error body\"}")
        });
    Err(UpstreamFailure::Http {
        status,
        body,
        headers,
        forward_headers,
    })
}

fn forwarding_headers(headers: &reqwest::header::HeaderMap) -> Vec<HeaderEntry> {
    headers
        .iter()
        .filter_map(|(name, value)| {
            let lower = name.as_str().to_ascii_lowercase();
            let eligible = lower == "retry-after"
                || lower.starts_with("x-ratelimit-")
                || lower.starts_with("anthropic-ratelimit-");
            if !eligible {
                return None;
            }
            value.to_str().ok().map(|value| HeaderEntry {
                name: lower,
                value: value.trim().to_string(),
            })
        })
        .collect()
}

/// Reads a non-stream upstream body with a total timeout.
pub async fn read_non_stream_body(
    response: reqwest::Response,
    timeout: Duration,
) -> Result<Bytes, UpstreamFailure> {
    match tokio::time::timeout(timeout, response.bytes()).await {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(err)) => Err(UpstreamFailure::Transport {
            message: format!("failed reading upstream body: {err}"),
            timeout: err.is_timeout(),
        }),
        Err(_) => Err(UpstreamFailure::Transport {
            message: format!("upstream body read timed out after {}s", timeout.as_secs()),
            timeout: true,
        }),
    }
}

pub fn json_response(status: StatusCode, value: &serde_json::Value) -> Response {
    match serde_json::to_vec(value) {
        Ok(bytes) => Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(bytes))
            .unwrap_or_else(|_| Response::new(Body::empty())),
        Err(_) => proxy_error_response(
            Protocol::OpenAi,
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to serialize response",
        ),
    }
}

/// Formats an error response in the client's inbound protocol.
pub fn proxy_error_response(inbound: Protocol, status: StatusCode, message: &str) -> Response {
    let body = agentx_core::codec::encode_error(inbound, status.as_u16(), message);
    json_response(status, &body)
}

/// Rewrites the model field of a same-protocol non-stream response and extracts usage.
pub fn rewrite_same_protocol_response(
    raw: &[u8],
    protocol: Protocol,
    requested_model: &str,
) -> Result<(Option<Vec<u8>>, Usage), String> {
    let mut value = serde_json::from_slice::<serde_json::Value>(raw)
        .map_err(|err| format!("upstream returned invalid JSON: {err}"))?;
    let decoded = agentx_core::codec::decode_response(protocol, &value)
        .map_err(|err| format!("upstream returned invalid response: {err}"))?;
    let usage = decoded.usage;
    let mut changed = rewrite_response_model_value(protocol, &mut value, requested_model);
    if protocol == Protocol::Anthropic {
        if let Some(content) = value
            .get_mut("content")
            .and_then(serde_json::Value::as_array_mut)
        {
            for block in content {
                if let Some(obj) = block.as_object_mut() {
                    if obj.get("type").and_then(serde_json::Value::as_str) == Some("thinking")
                        && !obj
                            .get("signature")
                            .is_some_and(serde_json::Value::is_string)
                    {
                        obj.insert(
                            "signature".to_string(),
                            serde_json::Value::String(String::new()),
                        );
                        changed = true;
                    }
                }
            }
        }
    }
    let rewritten = if changed {
        serde_json::to_vec(&value).ok()
    } else {
        None
    };
    Ok((rewritten, usage))
}

fn rewrite_response_model_value(
    protocol: Protocol,
    value: &mut serde_json::Value,
    requested_model: &str,
) -> bool {
    let Some(obj) = value.as_object_mut() else {
        return false;
    };
    let key = match protocol {
        Protocol::Gemini => "modelVersion",
        _ => "model",
    };
    if obj.contains_key(key) {
        obj.insert(
            key.to_string(),
            serde_json::Value::String(requested_model.to_string()),
        );
        true
    } else {
        false
    }
}

fn rewrite_stream_event_model(
    protocol: Protocol,
    value: &mut serde_json::Value,
    requested_model: &str,
) -> bool {
    match protocol {
        Protocol::OpenAi => {
            if let Some(obj) = value.as_object_mut() {
                if obj.contains_key("model") {
                    obj.insert(
                        "model".to_string(),
                        serde_json::Value::String(requested_model.to_string()),
                    );
                    return true;
                }
            }
            false
        }
        Protocol::Anthropic => {
            let mut changed = false;
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("message_start") => {
                    if let Some(msg) = value
                        .get_mut("message")
                        .and_then(serde_json::Value::as_object_mut)
                    {
                        msg.insert(
                            "model".to_string(),
                            serde_json::Value::String(requested_model.to_string()),
                        );
                        changed = true;
                    }
                }
                Some("content_block_start") => {
                    if let Some(block) = value
                        .get_mut("content_block")
                        .and_then(serde_json::Value::as_object_mut)
                    {
                        if block.get("type").and_then(serde_json::Value::as_str) == Some("thinking")
                            && !block
                                .get("signature")
                                .is_some_and(serde_json::Value::is_string)
                        {
                            block.insert(
                                "signature".to_string(),
                                serde_json::Value::String(String::new()),
                            );
                            changed = true;
                        }
                    }
                }
                _ => {}
            }
            changed
        }
        Protocol::Responses => {
            if let Some(resp) = value
                .get_mut("response")
                .and_then(serde_json::Value::as_object_mut)
            {
                if resp.contains_key("model") {
                    resp.insert(
                        "model".to_string(),
                        serde_json::Value::String(requested_model.to_string()),
                    );
                    return true;
                }
            }
            false
        }
        Protocol::Gemini => {
            if let Some(obj) = value.as_object_mut() {
                if obj.contains_key("modelVersion") {
                    obj.insert(
                        "modelVersion".to_string(),
                        serde_json::Value::String(requested_model.to_string()),
                    );
                    return true;
                }
            }
            false
        }
    }
}

fn merge_latest(current: &mut Usage, incoming: Usage) {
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

fn merge_ir_usage(current: &mut Usage, incoming: Usage) {
    merge_latest(current, incoming);
}

/// Target, client-facing model, timing, attribution and security state shared
/// by both streaming paths.
pub struct StreamContext {
    pub target: ProviderTarget,
    pub requested_model: String,
    pub started: Instant,
    pub request_timeout: Duration,
    pub agent: Option<String>,
    pub account: Option<String>,
    pub reasoning_effort: Option<String>,
    pub security: Option<SecurityRecord>,
    pub security_engine: Arc<SecurityEngine>,
    pub diagnostics: RequestDiagnostics,
}

/// Parameters for same-protocol passthrough streaming.
pub struct PassthroughParams {
    pub protocol: Protocol,
    pub gemini_json_array: bool,
    pub usage_store: UsageStore,
    pub ctx: StreamContext,
}

/// Fast path for same-protocol requests: streams upstream SSE verbatim while
/// rewriting model fields and tracking usage. When a Gemini client did not ask
/// for SSE, upstream SSE chunks are wrapped back into a JSON array.
pub fn stream_same_protocol_passthrough(
    response: reqwest::Response,
    params: PassthroughParams,
) -> Response {
    let PassthroughParams {
        protocol,
        gemini_json_array,
        usage_store,
        ctx,
    } = params;
    let StreamContext {
        target,
        requested_model,
        started,
        request_timeout,
        agent,
        account,
        reasoning_effort,
        security,
        security_engine,
        mut diagnostics,
    } = ctx;
    let byte_stream = response
        .bytes_stream()
        .map(|item| item.map_err(std::io::Error::other));
    let mut lines = BufReader::new(StreamReader::new(byte_stream)).lines();
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, Infallible>>(32);

    tokio::spawn(async move {
        let mut decoder = StreamDecoder::for_protocol(protocol);
        let mut restorer = security
            .as_ref()
            .is_some_and(|record| record.masked > 0)
            .then(|| security_engine.stream_restorer());
        let mut usage = Usage::default();
        let mut saw_done = false;
        let mut saw_terminal = false;
        let mut json_first = true;
        let mut stream_error: Option<String> = None;
        let mut first_token_ms: Option<u64> = None;

        loop {
            match tokio::time::timeout(request_timeout, lines.next_line()).await {
                Ok(Ok(Some(line))) => {
                    crate::diagnostics::push_stream_preview(&mut diagnostics, &line);
                    if stream_line_terminal(protocol, &line) {
                        saw_terminal = true;
                    }
                    let trimmed = line.trim_start();
                    if protocol == Protocol::OpenAi
                        && trimmed.starts_with("data:")
                        && line.contains("[DONE]")
                    {
                        saw_done = true;
                    }
                    let data_opt = if let Some(rest) = trimmed.strip_prefix("data:") {
                        Some(rest.strip_prefix(' ').unwrap_or(rest).trim())
                    } else if trimmed.starts_with('{') {
                        Some(trimmed)
                    } else {
                        None
                    };

                    let mut out_line = line.clone();
                    let skip_line = gemini_json_array;
                    if let Some(data) = data_opt {
                        if data.is_empty() || data == "[DONE]" {
                            if gemini_json_array {
                                continue;
                            }
                        } else if let Ok(mut value) =
                            serde_json::from_str::<serde_json::Value>(data)
                        {
                            let mut changed =
                                rewrite_stream_event_model(protocol, &mut value, &requested_model);
                            if let Some(restorer) = restorer.as_mut() {
                                changed |= restorer.restore_json_value(&mut value, "");
                            }
                            let serialized = if changed || gemini_json_array {
                                serde_json::to_string(&value).ok()
                            } else {
                                None
                            };
                            let events = if protocol == Protocol::OpenAi {
                                decoder.push_value(value).unwrap_or_default()
                            } else {
                                decoder.push_data(data)
                            };
                            for ev in events {
                                if first_token_ms.is_none() && is_first_token_event(&ev) {
                                    first_token_ms = Some(started.elapsed().as_millis() as u64);
                                }
                                if let StreamEvent::MessageDelta { usage: Some(u), .. } = ev {
                                    merge_ir_usage(&mut usage, u);
                                }
                            }
                            if gemini_json_array {
                                let json = serialized.unwrap_or_else(|| data.to_string());
                                let prefix = if json_first { "[" } else { ",\n" };
                                json_first = false;
                                if tx
                                    .send(Ok(Bytes::from(format!("{prefix}{json}"))))
                                    .await
                                    .is_err()
                                {
                                    stream_error
                                        .get_or_insert_with(|| "client disconnected".into());
                                    break;
                                }
                                continue;
                            }
                            if changed {
                                if let Some(json) = serialized {
                                    out_line = format!("data: {json}");
                                }
                            }
                        } else if gemini_json_array {
                            let prefix = if json_first { "[" } else { ",\n" };
                            json_first = false;
                            if tx
                                .send(Ok(Bytes::from(format!("{prefix}{data}"))))
                                .await
                                .is_err()
                            {
                                stream_error.get_or_insert_with(|| "client disconnected".into());
                                break;
                            }
                            continue;
                        }
                    }

                    if skip_line {
                        continue;
                    }
                    let mut buf = out_line.into_bytes();
                    buf.push(b'\n');
                    if tx.send(Ok(Bytes::from(buf))).await.is_err() {
                        stream_error.get_or_insert_with(|| "client disconnected".into());
                        break;
                    }
                }
                Ok(Ok(None)) => {
                    if !saw_terminal {
                        stream_error.get_or_insert_with(|| {
                            "upstream stream ended before completion".to_string()
                        });
                    }
                    break;
                }
                Ok(Err(err)) => {
                    stream_error = Some(format!("upstream stream read error: {err}"));
                    break;
                }
                Err(_) => {
                    if !saw_terminal {
                        stream_error = Some(format!(
                            "upstream stream idle timeout after {}s",
                            request_timeout.as_secs()
                        ));
                    }
                    break;
                }
            }
        }

        if let Some(message) = stream_error
            .as_deref()
            .filter(|message| *message != "client disconnected")
        {
            if gemini_json_array {
                let payload = serde_json::to_string(&agentx_core::codec::encode_error(
                    Protocol::Gemini,
                    502,
                    message,
                ))
                .unwrap_or_default();
                let prefix = if json_first { "[" } else { ",\n" };
                json_first = false;
                let _ = tx.send(Ok(Bytes::from(format!("{prefix}{payload}")))).await;
            } else {
                let _ = tx
                    .send(Ok(Bytes::from(stream_error_frame(protocol, message))))
                    .await;
            }
        }

        if protocol == Protocol::OpenAi && !gemini_json_array && !saw_done && stream_error.is_none()
        {
            let _ = tx.send(Ok(Bytes::from_static(b"data: [DONE]\n\n"))).await;
        }
        if gemini_json_array {
            let closing: &[u8] = if json_first { b"[]" } else { b"\n]\n" };
            let _ = tx.send(Ok(Bytes::copy_from_slice(closing))).await;
        }
        drop(tx);

        record_stream_usage(
            &usage_store,
            StreamUsageMeta {
                target,
                inbound_protocol: protocol,
                requested_model,
                started,
                agent,
                account,
                reasoning_effort,
                security,
                diagnostics,
            },
            StreamOutcome {
                usage: Some(usage),
                stream_error,
                first_token_ms,
            },
        )
        .await;
    });

    let content_type = if gemini_json_array {
        "application/json"
    } else {
        "text/event-stream; charset=utf-8"
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-cache")
        .header(header::CONNECTION, "keep-alive")
        .body(Body::from_stream(ReceiverStream::new(rx)))
        .unwrap_or_else(|_| {
            proxy_error_response(
                Protocol::OpenAi,
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to build stream response",
            )
        })
}

/// Parameters for cross-protocol stream translation.
pub struct StreamTranslateParams {
    pub upstream_protocol: Protocol,
    pub inbound_protocol: Protocol,
    pub gemini_json_array: bool,
    pub usage_store: UsageStore,
    pub ctx: StreamContext,
}

/// Converts upstream SSE into the client's inbound stream protocol via IR events.
pub fn stream_translated(response: reqwest::Response, params: StreamTranslateParams) -> Response {
    let StreamTranslateParams {
        upstream_protocol,
        inbound_protocol,
        gemini_json_array,
        usage_store,
        ctx,
    } = params;
    let StreamContext {
        target,
        requested_model,
        started,
        request_timeout,
        agent,
        account,
        reasoning_effort,
        security,
        security_engine,
        mut diagnostics,
    } = ctx;

    let byte_stream = response
        .bytes_stream()
        .map(|item| item.map_err(std::io::Error::other));
    let mut lines = BufReader::new(StreamReader::new(byte_stream)).lines();
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, Infallible>>(32);

    tokio::spawn(async move {
        let mut decoder = StreamDecoder::for_protocol(upstream_protocol);
        let mut encoder = StreamEncoder::for_protocol(
            inbound_protocol,
            StreamEncodeOptions {
                model: requested_model.clone(),
            },
        );
        let mut restorer = security
            .as_ref()
            .is_some_and(|record| record.masked > 0)
            .then(|| security_engine.stream_restorer());

        let mut usage = Usage::default();
        let mut stream_error: Option<String> = None;
        let mut saw_terminal = false;
        let mut json_first = true;
        let mut first_token_ms: Option<u64> = None;

        macro_rules! deliver_frames {
            ($frames:expr) => {{
                for frame in $frames {
                    let payload_bytes = if gemini_json_array {
                        let json_str = extract_frame_data(&frame);
                        if json_str.is_empty() {
                            continue;
                        }
                        let prefix = if json_first { "[" } else { ",\n" };
                        json_first = false;
                        format!("{prefix}{json_str}").into_bytes()
                    } else {
                        frame.into_bytes()
                    };
                    if tx.send(Ok(Bytes::from(payload_bytes))).await.is_err() {
                        stream_error.get_or_insert_with(|| "client disconnected".into());
                        break;
                    }
                }
            }};
        }

        loop {
            if stream_error.as_deref() == Some("client disconnected") || stream_error.is_some() {
                break;
            }
            match tokio::time::timeout(request_timeout, lines.next_line()).await {
                Ok(Ok(Some(line))) => {
                    crate::diagnostics::push_stream_preview(&mut diagnostics, &line);
                    if stream_line_terminal(upstream_protocol, &line) {
                        saw_terminal = true;
                    }
                    let trimmed = line.trim();
                    let data_opt: Option<&str> = if let Some(rest) = trimmed.strip_prefix("data:") {
                        Some(rest.strip_prefix(' ').unwrap_or(rest).trim())
                    } else if trimmed.starts_with('{') {
                        // Some upstreams emit NDJSON without the `data:` prefix.
                        Some(trimmed)
                    } else {
                        None
                    };

                    if let Some(data) = data_opt {
                        if data.is_empty() {
                            continue;
                        }
                        let mut events = decoder.push_data(data);
                        if let Some(restorer) = restorer.as_mut() {
                            for ev in &mut events {
                                restorer.restore_ir_event(ev);
                            }
                        }
                        for ev in &events {
                            if first_token_ms.is_none() && is_first_token_event(ev) {
                                first_token_ms = Some(started.elapsed().as_millis() as u64);
                            }
                            if let agentx_core::ir::StreamEvent::MessageDelta {
                                usage: Some(u),
                                ..
                            } = ev
                            {
                                merge_ir_usage(&mut usage, *u);
                            }
                            if let agentx_core::ir::StreamEvent::Error { message } = ev {
                                stream_error.get_or_insert_with(|| message.clone());
                            }
                        }
                        let mut frames = Vec::new();
                        for ev in events {
                            if is_empty_restored_delta(&ev) {
                                continue;
                            }
                            frames.extend(encoder.push(&ev));
                        }
                        deliver_frames!(frames);
                        if stream_error.is_some() {
                            break;
                        }
                    }
                }
                Ok(Ok(None)) => {
                    if !saw_terminal {
                        stream_error.get_or_insert_with(|| {
                            "upstream stream ended before completion".to_string()
                        });
                    }
                    break;
                }
                Ok(Err(err)) => {
                    stream_error = Some(format!("upstream stream read error: {err}"));
                    break;
                }
                Err(_) => {
                    if !saw_terminal {
                        stream_error = Some(format!(
                            "upstream stream idle timeout after {}s",
                            request_timeout.as_secs()
                        ));
                    }
                    break;
                }
            }
        }

        if let Some(message) = stream_error
            .clone()
            .filter(|message| message != "client disconnected")
        {
            if first_token_ms.is_none() {
                let _ = decoder.finish();
            }
            let frames = encoder.push(&StreamEvent::Error { message });
            deliver_frames!(frames);
        } else if stream_error.is_none() {
            let tail_events = decoder.finish();
            for ev in &tail_events {
                if first_token_ms.is_none() && is_first_token_event(ev) {
                    first_token_ms = Some(started.elapsed().as_millis() as u64);
                }
                if let agentx_core::ir::StreamEvent::MessageDelta { usage: Some(u), .. } = ev {
                    merge_ir_usage(&mut usage, *u);
                }
            }
            let mut frames = Vec::new();
            for ev in tail_events {
                frames.extend(encoder.push(&ev));
            }
            frames.extend(encoder.finish());
            deliver_frames!(frames);
        } else {
            // Client went away; still close our encoder internally.
            let _ = encoder.finish();
        }

        if gemini_json_array {
            let closing: &[u8] = if json_first { b"[]" } else { b"\n]\n" };
            let _ = tx.send(Ok(Bytes::copy_from_slice(closing))).await;
        }

        drop(tx);

        record_stream_usage(
            &usage_store,
            StreamUsageMeta {
                target,
                inbound_protocol,
                requested_model,
                started,
                agent,
                account,
                reasoning_effort,
                security,
                diagnostics,
            },
            StreamOutcome {
                usage: Some(usage),
                stream_error,
                first_token_ms,
            },
        )
        .await;
    });

    let content_type = if gemini_json_array {
        "application/json"
    } else {
        "text/event-stream; charset=utf-8"
    };

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-cache")
        .body(Body::from_stream(ReceiverStream::new(rx)))
        .unwrap_or_else(|_| {
            proxy_error_response(
                Protocol::OpenAi,
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to build stream response",
            )
        })
}

fn extract_frame_data(frame: &str) -> &str {
    frame
        .lines()
        .find_map(|l| l.strip_prefix("data:"))
        .map(str::trim)
        .unwrap_or("")
}

/// 首个输出增量（文本、思考或工具参数）到达即视为首字。
fn is_first_token_event(event: &StreamEvent) -> bool {
    match event {
        StreamEvent::TextDelta { text, .. } | StreamEvent::ThinkingDelta { text, .. } => {
            !text.is_empty()
        }
        StreamEvent::ToolArgsDelta { json, .. } => !json.is_empty(),
        _ => false,
    }
}

fn is_empty_restored_delta(event: &StreamEvent) -> bool {
    match event {
        StreamEvent::TextDelta { text, .. } => text.is_empty(),
        StreamEvent::ToolArgsDelta { json, .. } => json.is_empty(),
        _ => false,
    }
}

/// Whether one upstream SSE/NDJSON line is the protocol's terminal success
/// marker. Used to distinguish a clean stream end from a truncated upstream
/// connection that closed after headers without sending completion.
fn stream_line_terminal(protocol: Protocol, line: &str) -> bool {
    let trimmed = line.trim();
    let data = if let Some(rest) = trimmed.strip_prefix("data:") {
        rest.trim()
    } else if trimmed.starts_with('{') {
        trimmed
    } else {
        return false;
    };
    if protocol == Protocol::OpenAi && data == "[DONE]" {
        return true;
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(data) else {
        return false;
    };
    match protocol {
        Protocol::OpenAi => value
            .get("choices")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|choices| {
                choices.iter().any(|choice| {
                    choice
                        .get("finish_reason")
                        .is_some_and(|reason| !reason.is_null())
                })
            }),
        Protocol::Anthropic => value
            .get("type")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|kind| kind == "message_stop"),
        Protocol::Responses => value
            .get("type")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|kind| {
                matches!(
                    kind,
                    "response.completed" | "response.incomplete" | "response.failed"
                )
            }),
        Protocol::Gemini => value
            .get("candidates")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|candidates| {
                candidates.iter().any(|candidate| {
                    candidate
                        .get("finishReason")
                        .or_else(|| candidate.get("finish_reason"))
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|reason| !reason.is_empty())
                })
            }),
    }
}

/// Formats a protocol-native error event for a same-protocol passthrough stream
/// that broke after headers had already been sent.
fn stream_error_frame(protocol: Protocol, message: &str) -> String {
    let data = |value: &serde_json::Value| serde_json::to_string(value).unwrap_or_default();
    match protocol {
        Protocol::OpenAi => format!(
            "data: {}\n\ndata: [DONE]\n\n",
            data(&agentx_core::ir::openai_error_body(
                message,
                "server_error",
                "upstream_error"
            ))
        ),
        Protocol::Responses => format!(
            "event: error\ndata: {}\n\n",
            data(&serde_json::json!({
                "type": "error",
                "error": {
                    "type": "server_error",
                    "message": message,
                    "code": "upstream_error"
                }
            }))
        ),
        Protocol::Anthropic => format!(
            "event: error\ndata: {}\n\n",
            data(&serde_json::json!({
                "type": "error",
                "error": { "type": "api_error", "message": message }
            }))
        ),
        Protocol::Gemini => format!(
            "data: {}\n\n",
            data(&agentx_core::codec::encode_error(
                Protocol::Gemini,
                502,
                message
            ))
        ),
    }
}

/// Attribution and timing fields shared by every streamed usage row.
struct StreamUsageMeta {
    target: ProviderTarget,
    inbound_protocol: Protocol,
    requested_model: String,
    started: Instant,
    agent: Option<String>,
    account: Option<String>,
    reasoning_effort: Option<String>,
    security: Option<SecurityRecord>,
    diagnostics: RequestDiagnostics,
}

/// How a relayed stream ended, persisted alongside its usage.
struct StreamOutcome {
    usage: Option<Usage>,
    stream_error: Option<String>,
    first_token_ms: Option<u64>,
}

async fn record_stream_usage(store: &UsageStore, meta: StreamUsageMeta, outcome: StreamOutcome) {
    let StreamUsageMeta {
        target,
        inbound_protocol,
        requested_model,
        started,
        agent,
        account,
        reasoning_effort,
        security,
        diagnostics,
    } = meta;
    let StreamOutcome {
        usage,
        stream_error,
        first_token_ms,
    } = outcome;
    let u = usage.unwrap_or_default();
    let request_id = crate::diagnostics::new_request_id();
    let mut diagnostics = diagnostics;
    diagnostics.response_status =
        if stream_error.is_some() && stream_error.as_deref() != Some("client disconnected") {
            502
        } else {
            200
        };
    let record = UsageRecord {
        timestamp_ms: crate::now_ms(),
        kind: "chat".into(),
        inbound_protocol: Some(inbound_protocol.as_str().to_string()),
        upstream_protocol: Some(target.protocol.as_str().to_string()),
        request_id: Some(request_id.clone()),
        provider_id: target.provider.id.clone(),
        model: requested_model,
        upstream_model: target.upstream_model,
        stream: true,
        status: if stream_error.is_some() && stream_error.as_deref() != Some("client disconnected")
        {
            502
        } else {
            200
        },
        duration_ms: started.elapsed().as_millis() as u64,
        prompt_tokens: u.prompt_tokens,
        completion_tokens: u.completion_tokens,
        total_tokens: u.total_tokens,
        cache_read_tokens: u.cache_read_tokens,
        cache_write_tokens: u.cache_write_tokens,
        error: stream_error.filter(|e| e != "client disconnected"),
        agent,
        account,
        reasoning_effort,
        first_token_ms,
        security,
    };
    let (detail_result, append_result) = tokio::join!(
        store.save_detail(&request_id, &diagnostics),
        store.append(&record)
    );
    if let Err(err) = detail_result {
        tracing::warn!(%err, "failed to persist stream request diagnostics");
    }
    if let Err(err) = append_result {
        tracing::warn!(%err, "failed to persist stream usage record");
    }
}
