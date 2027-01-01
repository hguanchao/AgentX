//! Bounded, redacted request/response diagnostics for the usage request detail dialog.

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};

use agentx_usage::{HeaderEntry, RequestDiagnostics};
use axum::http::HeaderMap;
use serde_json::Value;

use crate::upstream::UpstreamFailure;

pub(crate) const BODY_PREVIEW_LIMIT: usize = 8 * 1024;
const HEADER_VALUE_LIMIT: usize = 280;
const MAX_HEADERS: usize = 60;

static REQUEST_SEQ: AtomicU64 = AtomicU64::new(0);

pub(crate) fn new_request_id() -> String {
    format!(
        "{}-{}",
        crate::now_ms(),
        REQUEST_SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

fn sensitive_header(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "authorization"
        || lower == "proxy-authorization"
        || lower.contains("cookie")
        || lower.contains("api-key")
        || lower.contains("apikey")
        || lower.contains("token")
        || lower.contains("secret")
        || lower.contains("password")
}

fn redact_header_value(name: &str, value: &str) -> String {
    if !sensitive_header(name) {
        return truncate_text(value.trim(), HEADER_VALUE_LIMIT);
    }
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("bearer ") {
        "Bearer ••••••••".to_string()
    } else if lower.starts_with("basic ") {
        "Basic ••••••••".to_string()
    } else {
        "••••••••".to_string()
    }
}

fn header_entry(name: &str, value: &str) -> HeaderEntry {
    HeaderEntry {
        name: name.to_ascii_lowercase(),
        value: redact_header_value(name, value),
    }
}

pub(crate) fn header_entries(headers: &HeaderMap) -> Vec<HeaderEntry> {
    headers
        .iter()
        .take(MAX_HEADERS)
        .map(|(name, value)| {
            let name = name.as_str();
            let value = value
                .to_str()
                .map(str::to_string)
                .unwrap_or_else(|_| "<非 UTF-8 值>".to_string());
            header_entry(name, &value)
        })
        .collect()
}

pub(crate) fn header_pairs(headers: &[(String, String)]) -> Vec<HeaderEntry> {
    headers
        .iter()
        .take(MAX_HEADERS)
        .map(|(name, value)| header_entry(name, value))
        .collect()
}

fn truncate_text(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

struct PreviewWriter {
    buf: Vec<u8>,
    limit: usize,
    truncated: bool,
}

impl Write for PreviewWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let remaining = self.limit.saturating_sub(self.buf.len());
        if remaining == 0 {
            self.truncated = true;
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "preview limit reached",
            ));
        }
        let take = data.len().min(remaining);
        self.buf.extend_from_slice(&data[..take]);
        if take < data.len() {
            self.truncated = true;
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "preview limit reached",
            ));
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Serializes a JSON value only up to the preview limit, avoiding full-body
/// serialization for large payloads.
pub(crate) fn json_preview(value: &Value) -> (String, bool) {
    let mut writer = PreviewWriter {
        buf: Vec::with_capacity(512),
        limit: BODY_PREVIEW_LIMIT,
        truncated: false,
    };
    if serde_json::to_writer(&mut writer, value).is_err() && !writer.truncated {
        return (String::new(), false);
    }
    let text = String::from_utf8_lossy(&writer.buf).into_owned();
    (text, writer.truncated)
}

pub(crate) fn bytes_preview(bytes: &[u8]) -> (String, bool) {
    let truncated = bytes.len() > BODY_PREVIEW_LIMIT;
    if !truncated {
        return (String::from_utf8_lossy(bytes).into_owned(), false);
    }
    let mut end = BODY_PREVIEW_LIMIT;
    while end > 0 && (bytes[end] & 0xC0) == 0x80 {
        end -= 1;
    }
    (String::from_utf8_lossy(&bytes[..end]).into_owned(), true)
}

fn sanitize_url(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else {
        return url.to_string();
    };
    let query = query
        .split('&')
        .map(|pair| {
            let Some((key, _)) = pair.split_once('=') else {
                return pair.to_string();
            };
            let lower = key.to_ascii_lowercase();
            if lower.contains("key")
                || lower.contains("token")
                || lower.contains("secret")
                || lower.contains("auth")
            {
                format!("{key}=••••")
            } else {
                pair.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("&");
    format!("{base}?{query}")
}

pub(crate) fn build_request_diagnostics(
    inbound_headers: &[HeaderEntry],
    upstream_url: &str,
    upstream_headers: &[(String, String)],
    request_body: &Value,
    stream: bool,
) -> RequestDiagnostics {
    let (request_body, request_body_truncated) = json_preview(request_body);
    RequestDiagnostics {
        method: "POST".to_string(),
        upstream_url: sanitize_url(upstream_url),
        inbound_headers: inbound_headers.to_vec(),
        upstream_headers: header_pairs(upstream_headers),
        request_body,
        request_body_truncated,
        response_status: 0,
        response_headers: Vec::new(),
        response_body: String::new(),
        response_body_truncated: false,
        stream,
    }
}

pub(crate) fn apply_failure_diagnostics(
    diagnostics: &mut RequestDiagnostics,
    failure: &UpstreamFailure,
) {
    match failure {
        UpstreamFailure::Http {
            status,
            body,
            headers,
            ..
        } => {
            diagnostics.response_status = status.as_u16();
            diagnostics.response_headers = headers.clone();
            let (text, truncated) = bytes_preview(body);
            diagnostics.response_body = text;
            diagnostics.response_body_truncated = truncated;
        }
        UpstreamFailure::Transport { message, .. } => {
            diagnostics.response_status = 0;
            let (text, truncated) = truncate_bytes(message.as_bytes(), BODY_PREVIEW_LIMIT);
            diagnostics.response_body = text;
            diagnostics.response_body_truncated = truncated;
        }
    }
}

fn truncate_bytes(bytes: &[u8], limit: usize) -> (String, bool) {
    let truncated = bytes.len() > limit;
    if !truncated {
        return (String::from_utf8_lossy(bytes).into_owned(), false);
    }
    let mut end = limit;
    while end > 0 && (bytes[end] & 0xC0) == 0x80 {
        end -= 1;
    }
    (String::from_utf8_lossy(&bytes[..end]).into_owned(), true)
}

/// Appends one upstream stream line to the diagnostics response preview.
pub(crate) fn push_stream_preview(diagnostics: &mut RequestDiagnostics, line: &str) {
    if diagnostics.response_body_truncated {
        return;
    }
    let line_bytes = line.len() + 1;
    if diagnostics.response_body.len() + line_bytes <= BODY_PREVIEW_LIMIT {
        diagnostics.response_body.push_str(line);
        diagnostics.response_body.push('\n');
        return;
    }
    let remaining = BODY_PREVIEW_LIMIT.saturating_sub(diagnostics.response_body.len());
    let prefix = truncate_text(line, remaining);
    diagnostics.response_body.push_str(&prefix);
    diagnostics.response_body_truncated = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use serde_json::json;

    #[test]
    fn headers_redact_credentials() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "authorization",
            HeaderValue::from_static("Bearer sk-secret-value"),
        );
        headers.insert("x-api-key", HeaderValue::from_static("token-123456"));
        headers.insert("user-agent", HeaderValue::from_static("qoder/1.0"));
        let entries = header_entries(&headers);
        let auth = entries.iter().find(|h| h.name == "authorization").unwrap();
        assert_eq!(auth.value, "Bearer ••••••••");
        let api_key = entries.iter().find(|h| h.name == "x-api-key").unwrap();
        assert_eq!(api_key.value, "••••••••");
        let ua = entries.iter().find(|h| h.name == "user-agent").unwrap();
        assert_eq!(ua.value, "qoder/1.0");
    }

    #[test]
    fn previews_are_bounded_and_marked_truncated() {
        let huge = json!({ "model": "m", "input": "x".repeat(20_000) });
        let (preview, truncated) = json_preview(&huge);
        assert!(truncated);
        assert!(preview.len() <= BODY_PREVIEW_LIMIT);
        assert!(!preview.contains(&"x".repeat(9000)));

        let bytes = vec![b'a'; BODY_PREVIEW_LIMIT + 10];
        let (text, truncated) = bytes_preview(&bytes);
        assert!(truncated);
        assert_eq!(text.len(), BODY_PREVIEW_LIMIT);

        let mut diag = RequestDiagnostics::default();
        for _ in 0..500 {
            push_stream_preview(&mut diag, "data: {\"delta\":\"hello\"}");
        }
        assert!(diag.response_body_truncated);
        assert!(diag.response_body.len() <= BODY_PREVIEW_LIMIT);
    }

    #[test]
    fn urls_redact_query_secrets() {
        assert_eq!(
            sanitize_url("https://example.test/v1/models?key=secret&alt=sse"),
            "https://example.test/v1/models?key=••••&alt=sse"
        );
    }
}
