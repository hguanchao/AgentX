//! Provider probing: model catalogs, minimal test calls and protocol detection.
//!
//! These helpers never persist configuration; they validate the draft values
//! typed in the provider dialog (or reuse the stored provider settings).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use agentx_config::AppConfig;
use agentx_core::codec::apply_extra_body;
use agentx_core::{ClientIdentity, Protocol};
use reqwest::header::ACCEPT;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::client_identity::apply_client_identity;

const MODELS_TIMEOUT: Duration = Duration::from_secs(30);
const TEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_ERROR_CHARS: usize = 240;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsInput {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub protocol: Protocol,
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub headers: Option<HashMap<String, String>>,
    #[serde(default)]
    pub extra_body: Option<HashMap<String, Value>>,
    #[serde(default)]
    pub client_identity: Option<ClientIdentity>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestInput {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub protocol: Protocol,
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub headers: Option<HashMap<String, String>>,
    #[serde(default)]
    pub extra_body: Option<HashMap<String, Value>>,
    #[serde(default)]
    pub client_identity: Option<ClientIdentity>,
    pub model: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectInput {
    #[serde(default)]
    pub id: Option<String>,
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub headers: Option<HashMap<String, String>>,
    #[serde(default)]
    pub extra_body: Option<HashMap<String, Value>>,
    #[serde(default)]
    pub client_identity: Option<ClientIdentity>,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestResult {
    pub ok: bool,
    pub status: Option<u16>,
    pub model: String,
    pub latency_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectAttempt {
    pub protocol: Protocol,
    pub ok: bool,
    pub latency_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectResult {
    pub detected: Option<Protocol>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub results: Vec<DetectAttempt>,
}

/// Effective draft/saved provider settings used for probing.
#[derive(Debug, Clone, Default)]
pub struct ProbeSettings {
    pub api_key: String,
    /// 探测时依次使用的密钥：表单里新增的密钥优先，其次是已保存的多密钥。
    pub api_keys: Vec<String>,
    pub headers: HashMap<String, String>,
    pub extra_body: HashMap<String, Value>,
    pub client_identity: ClientIdentity,
}

impl ProbeSettings {
    fn probe_keys(&self) -> Vec<String> {
        if self.api_keys.is_empty() {
            return vec![self.api_key.clone()];
        }
        self.api_keys.clone()
    }
}

/// Prefers values from the form; omitted fields fall back to the stored provider.
pub fn resolve_settings(
    cfg: &AppConfig,
    id: Option<&str>,
    api_key: Option<&str>,
    headers: Option<&HashMap<String, String>>,
    extra_body: Option<&HashMap<String, Value>>,
    client_identity: Option<ClientIdentity>,
) -> ProbeSettings {
    let saved = id.and_then(|id| cfg.providers.iter().find(|provider| provider.id == id));
    let mut keys: Vec<String> = Vec::new();
    if let Some(key) = api_key.map(str::trim).filter(|key| !key.is_empty()) {
        keys.push(key.to_string());
    }
    if let Some(provider) = saved {
        for key in &provider.api_keys {
            let key = key.trim();
            if !key.is_empty() && !keys.iter().any(|existing| existing == key) {
                keys.push(key.to_string());
            }
        }
    }
    if keys.is_empty() {
        keys.push(String::new());
    }
    let api_key = keys.first().cloned().unwrap_or_default();

    ProbeSettings {
        api_key,
        api_keys: keys,
        headers: headers
            .cloned()
            .or_else(|| saved.map(|provider| provider.headers.clone()))
            .unwrap_or_default(),
        extra_body: extra_body
            .cloned()
            .or_else(|| saved.map(|provider| provider.extra_body.clone()))
            .unwrap_or_default(),
        client_identity: client_identity
            .or_else(|| saved.map(|provider| provider.client_identity))
            .unwrap_or_default(),
    }
}

/// Fetches the upstream model list and normalizes ids across all four protocols.
/// A relay may give each key its own group and model list, so every key is asked
/// and the results are merged in key order.
pub async fn fetch_models(
    client: &Client,
    protocol: Protocol,
    base_url: &str,
    settings: &ProbeSettings,
) -> Result<Vec<String>, String> {
    let base = validate_base_url(base_url)?;
    let keys = settings.probe_keys();
    let mut merged: Vec<String> = Vec::new();
    let mut last_error: Option<String> = None;
    let mut succeeded = 0usize;
    for key in keys {
        let mut one = settings.clone();
        one.api_key = key;
        match fetch_models_with_key(client, protocol, &base, &one).await {
            Ok(models) => {
                succeeded += 1;
                for model in models {
                    if !merged.contains(&model) {
                        merged.push(model);
                    }
                }
            }
            Err(error) => last_error = Some(error),
        }
    }
    if succeeded == 0 {
        return Err(last_error.unwrap_or_else(|| "供应商未返回可用模型".to_string()));
    }
    Ok(merged)
}

async fn fetch_models_with_key(
    client: &Client,
    protocol: Protocol,
    base: &str,
    settings: &ProbeSettings,
) -> Result<Vec<String>, String> {
    let mut url = protocol.models_url(base);
    url = match protocol {
        Protocol::Gemini => with_query(&url, "pageSize", "1000"),
        Protocol::Anthropic => with_query(&url, "limit", "1000"),
        _ => url,
    };

    let mut request = client
        .get(&url)
        .timeout(MODELS_TIMEOUT)
        .header(ACCEPT, "application/json");
    let mut headers = protocol.auth_headers_with(&settings.api_key, &settings.headers);
    apply_client_identity(
        &mut headers,
        &settings.headers,
        settings.client_identity,
        None,
    );
    for (name, value) in headers {
        request = request.header(name.as_str(), value.as_str());
    }

    let response = request
        .send()
        .await
        .map_err(|err| describe_fetch_models_error(err, MODELS_TIMEOUT))?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|err| describe_fetch_models_error(err, MODELS_TIMEOUT))?;
    if !status.is_success() {
        return Err(probe_http_error(
            status.as_u16(),
            &body,
            settings.client_identity,
        ));
    }

    let value: Value =
        serde_json::from_str(&body).map_err(|_| "供应商返回的内容不是有效 JSON".to_string())?;
    extract_model_ids(protocol, &value)
}

/// Sends the smallest valid request for `model` and reports reachability.
/// Tries each key in turn so a model served only by one key can still pass.
pub async fn test_model(
    client: &Client,
    protocol: Protocol,
    base_url: &str,
    settings: &ProbeSettings,
    model: &str,
) -> Result<TestResult, String> {
    let base = validate_base_url(base_url)?;
    let model = model.trim();
    if model.is_empty() {
        return Err("请先选择或填写测试模型".to_string());
    }

    let (url, mut body) = probe_request(protocol, &base, model);
    apply_extra_body(&mut body, &settings.extra_body);

    let mut last_failure: Option<TestResult> = None;
    for key in settings.probe_keys() {
        let mut headers = protocol.auth_headers_with(&key, &settings.headers);
        apply_client_identity(
            &mut headers,
            &settings.headers,
            settings.client_identity,
            None,
        );

        let started = Instant::now();
        match probe_post(client, &url, "application/json", &headers, &body).await {
            Ok(response) => {
                let latency_ms = started.elapsed().as_millis() as u64;
                let status = response.status();
                let text = response.text().await.unwrap_or_default();
                if status.is_success() {
                    return Ok(TestResult {
                        ok: true,
                        status: Some(status.as_u16()),
                        model: model.to_string(),
                        latency_ms,
                        error: None,
                    });
                }
                if non_stream_unsupported(status, &text) {
                    let (stream_url, stream_body) =
                        streaming_probe_request(protocol, &base, model, &settings.extra_body);
                    let stream_started = Instant::now();
                    match probe_post(
                        client,
                        &stream_url,
                        "text/event-stream",
                        &headers,
                        &stream_body,
                    )
                    .await
                    {
                        Ok(stream_response) => {
                            let stream_status = stream_response.status();
                            let stream_latency = stream_started.elapsed().as_millis() as u64;
                            if stream_status.is_success() {
                                // 流式探活只确认上游接受请求并开始响应，不等待完整生成。
                                drop(stream_response);
                                return Ok(TestResult {
                                    ok: true,
                                    status: Some(stream_status.as_u16()),
                                    model: model.to_string(),
                                    latency_ms: stream_latency,
                                    error: None,
                                });
                            }
                            let stream_text = stream_response.text().await.unwrap_or_default();
                            if !matches!(stream_status.as_u16(), 404 | 405) {
                                last_failure = Some(TestResult {
                                    ok: false,
                                    status: Some(stream_status.as_u16()),
                                    model: model.to_string(),
                                    latency_ms: stream_latency,
                                    error: Some(probe_http_error(
                                        stream_status.as_u16(),
                                        &stream_text,
                                        settings.client_identity,
                                    )),
                                });
                                continue;
                            }
                        }
                        Err(err) => {
                            last_failure = Some(TestResult {
                                ok: false,
                                status: None,
                                model: model.to_string(),
                                latency_ms: stream_started.elapsed().as_millis() as u64,
                                error: Some(describe_transport_error(err)),
                            });
                            continue;
                        }
                    }
                }
                last_failure = Some(TestResult {
                    ok: false,
                    status: Some(status.as_u16()),
                    model: model.to_string(),
                    latency_ms,
                    error: Some(probe_http_error(
                        status.as_u16(),
                        &text,
                        settings.client_identity,
                    )),
                });
            }
            Err(err) => {
                last_failure = Some(TestResult {
                    ok: false,
                    status: None,
                    model: model.to_string(),
                    latency_ms: started.elapsed().as_millis() as u64,
                    error: Some(describe_transport_error(err)),
                });
            }
        }
    }

    Ok(last_failure.unwrap_or_else(|| TestResult {
        ok: false,
        status: None,
        model: model.to_string(),
        latency_ms: 0,
        error: Some("未配置 API 密钥".to_string()),
    }))
}

/// Detects which upstream protocol answers for the given base URL and settings.
///
/// Protocol-unique model catalogs (Gemini, Anthropic) are tried first; an
/// OpenAI-style catalog is disambiguated between Chat and Responses with a
/// minimal generation call. When no catalog responds, the optional model hint
/// is tried against all four protocols.
pub async fn detect_protocol(
    client: &Client,
    base_url: &str,
    settings: &ProbeSettings,
    model_hint: Option<&str>,
) -> Result<DetectResult, String> {
    let base = validate_base_url(base_url)?;
    let typed_model = model_hint.map(str::trim).filter(|model| !model.is_empty());

    let ((openai_list, openai_ms), (anthropic_list, anthropic_ms), (gemini_list, gemini_ms)) = tokio::join!(
        timed_fetch_models(client, Protocol::OpenAi, &base, settings),
        timed_fetch_models(client, Protocol::Anthropic, &base, settings),
        timed_fetch_models(client, Protocol::Gemini, &base, settings),
    );

    // Gemini's catalog path is protocol-unique and authenticated by x-goog-api-key.
    if let Ok(models) = &gemini_list {
        if !models.is_empty() {
            return Ok(DetectResult {
                detected: Some(Protocol::Gemini),
                model: typed_model
                    .map(str::to_string)
                    .or_else(|| models.first().cloned()),
                results: vec![DetectAttempt {
                    protocol: Protocol::Gemini,
                    ok: true,
                    latency_ms: gemini_ms,
                    error: None,
                }],
            });
        }
    }

    // An OpenAI-style catalog may be served by Chat, Responses or an
    // Anthropic-compatible relay, so disambiguate with a tiny generation call.
    let mut attempts: Vec<DetectAttempt> = Vec::new();
    if let Ok(models) = &openai_list {
        let model = typed_model
            .map(str::to_string)
            .or_else(|| models.first().cloned());
        if let Some(model) = model {
            let (chat, responses) = tokio::join!(
                timed_test(client, Protocol::OpenAi, &base, settings, &model),
                timed_test(client, Protocol::Responses, &base, settings, &model),
            );
            let chat_ok = chat.ok;
            let responses_ok = responses.ok;
            attempts.push(chat);
            attempts.push(responses);

            if chat_ok {
                return Ok(DetectResult {
                    detected: Some(Protocol::OpenAi),
                    model: Some(model),
                    results: attempts,
                });
            }
            if responses_ok {
                return Ok(DetectResult {
                    detected: Some(Protocol::Responses),
                    model: Some(model),
                    results: attempts,
                });
            }
        }
    }

    // Anthropic's /v1/models path is unique; accept it when no OpenAI-style
    // catalog answered. If both catalogs answered but Chat/Responses probes
    // failed, confirm Anthropic with a real generation probe when possible.
    if let Ok(models) = &anthropic_list {
        if !models.is_empty() {
            let anthropic_model = typed_model
                .map(str::to_string)
                .or_else(|| models.first().cloned());
            if openai_list.is_err() || attempts.is_empty() {
                return Ok(DetectResult {
                    detected: Some(Protocol::Anthropic),
                    model: anthropic_model,
                    results: vec![DetectAttempt {
                        protocol: Protocol::Anthropic,
                        ok: true,
                        latency_ms: anthropic_ms,
                        error: None,
                    }],
                });
            }
            if let Some(model) = anthropic_model {
                let probe = timed_test(client, Protocol::Anthropic, &base, settings, &model).await;
                let ok = probe.ok;
                attempts.push(probe);
                if ok {
                    return Ok(DetectResult {
                        detected: Some(Protocol::Anthropic),
                        model: Some(model),
                        results: attempts,
                    });
                }
            }
        }
    }

    // No usable catalog: fall back to testing a model hint on every protocol.
    if let Some(model) = typed_model {
        let (chat, responses, anthropic, gemini) = tokio::join!(
            timed_test(client, Protocol::OpenAi, &base, settings, model),
            timed_test(client, Protocol::Responses, &base, settings, model),
            timed_test(client, Protocol::Anthropic, &base, settings, model),
            timed_test(client, Protocol::Gemini, &base, settings, model),
        );
        attempts = vec![chat, responses, anthropic, gemini];
        let detected = attempts
            .iter()
            .find(|attempt| attempt.ok)
            .map(|attempt| attempt.protocol);
        return Ok(DetectResult {
            detected,
            model: Some(model.to_string()),
            results: attempts,
        });
    }

    if attempts.is_empty() {
        attempts.push(DetectAttempt {
            protocol: Protocol::OpenAi,
            ok: false,
            latency_ms: openai_ms,
            error: openai_list.err(),
        });
        attempts.push(DetectAttempt {
            protocol: Protocol::Anthropic,
            ok: false,
            latency_ms: anthropic_ms,
            error: anthropic_list.err(),
        });
        attempts.push(DetectAttempt {
            protocol: Protocol::Gemini,
            ok: false,
            latency_ms: gemini_ms,
            error: gemini_list.err(),
        });
    }

    Ok(DetectResult {
        detected: None,
        model: None,
        results: attempts,
    })
}

async fn timed_fetch_models(
    client: &Client,
    protocol: Protocol,
    base_url: &str,
    settings: &ProbeSettings,
) -> (Result<Vec<String>, String>, u64) {
    let started = Instant::now();
    let result = fetch_models(client, protocol, base_url, settings).await;
    (result, started.elapsed().as_millis() as u64)
}

async fn timed_test(
    client: &Client,
    protocol: Protocol,
    base_url: &str,
    settings: &ProbeSettings,
    model: &str,
) -> DetectAttempt {
    let started = Instant::now();
    match test_model(client, protocol, base_url, settings, model).await {
        Ok(result) => DetectAttempt {
            protocol,
            ok: result.ok,
            latency_ms: result.latency_ms,
            error: result.error,
        },
        Err(error) => DetectAttempt {
            protocol,
            ok: false,
            latency_ms: started.elapsed().as_millis() as u64,
            error: Some(error),
        },
    }
}

fn validate_base_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("接口地址不能为空".to_string());
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err("接口地址需以 http:// 或 https:// 开头".to_string());
    }
    Ok(trimmed.to_string())
}

fn with_query(url: &str, key: &str, value: &str) -> String {
    let separator = if url.contains('?') { '&' } else { '?' };
    format!("{url}{separator}{key}={value}")
}

async fn probe_post(
    client: &Client,
    url: &str,
    accept: &str,
    headers: &[(String, String)],
    body: &Value,
) -> Result<reqwest::Response, reqwest::Error> {
    let mut request = client
        .post(url)
        .timeout(TEST_TIMEOUT)
        .header(ACCEPT, accept)
        .json(body);
    for (name, value) in headers {
        request = request.header(name.as_str(), value.as_str());
    }
    request.send().await
}

/// Some providers (WorkBuddy 对话接口等)拒绝非流式请求，探活失败后需要改用流式请求。
fn non_stream_unsupported(status: reqwest::StatusCode, body: &str) -> bool {
    if status != reqwest::StatusCode::BAD_REQUEST
        && status != reqwest::StatusCode::UNPROCESSABLE_ENTITY
    {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    lower.contains("non-stream")
        && (lower.contains("not support") || lower.contains("unsupported"))
        || (lower.contains("stream") && lower.contains("must be true"))
}

fn streaming_probe_request(
    protocol: Protocol,
    base_url: &str,
    model: &str,
    extra_body: &HashMap<String, Value>,
) -> (String, Value) {
    let (url, mut body) = probe_request(protocol, base_url, model);
    apply_extra_body(&mut body, extra_body);
    if let Some(object) = body.as_object_mut() {
        object.insert("stream".to_string(), Value::Bool(true));
    }
    let url = match protocol {
        Protocol::Gemini => protocol.generation_url(base_url, model, true),
        _ => url,
    };
    (url, body)
}

fn probe_request(protocol: Protocol, base_url: &str, model: &str) -> (String, Value) {
    match protocol {
        Protocol::OpenAi => (
            protocol.chat_completions_url(base_url),
            json!({
                "model": model,
                "messages": [{ "role": "user", "content": "ping" }]
            }),
        ),
        Protocol::Responses => (
            protocol.upstream_url(base_url, model, false),
            json!({ "model": model, "input": "ping" }),
        ),
        Protocol::Anthropic => (
            protocol.upstream_url(base_url, model, false),
            json!({
                "model": model,
                "max_tokens": 16,
                "messages": [{ "role": "user", "content": "ping" }]
            }),
        ),
        Protocol::Gemini => (
            protocol.generation_url(base_url, model, false),
            json!({ "contents": [{ "parts": [{ "text": "ping" }] }] }),
        ),
    }
}

fn extract_model_ids(protocol: Protocol, value: &Value) -> Result<Vec<String>, String> {
    let mut out = Vec::new();

    if protocol == Protocol::Gemini {
        if let Some(models) = value.get("models").and_then(Value::as_array) {
            for entry in models {
                if let Some(methods) = entry
                    .get("supportedGenerationMethods")
                    .and_then(Value::as_array)
                {
                    let serves_generate = methods
                        .iter()
                        .any(|method| method.as_str() == Some("generateContent"));
                    if !serves_generate {
                        continue;
                    }
                }
                if let Some(name) = entry.get("name").and_then(Value::as_str) {
                    push_model_id(&mut out, name);
                }
            }
            return Ok(out);
        }
    }

    for field in ["data", "models"] {
        if let Some(items) = value.get(field).and_then(Value::as_array) {
            collect_model_items(items, &mut out);
            return Ok(out);
        }
    }
    if let Some(items) = value.as_array() {
        collect_model_items(items, &mut out);
        return Ok(out);
    }
    Err("无法识别供应商返回的模型列表".to_string())
}

fn collect_model_items(items: &[Value], out: &mut Vec<String>) {
    for item in items {
        let raw = match item {
            Value::String(text) => Some(text.as_str()),
            Value::Object(_) => item
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| item.get("name").and_then(Value::as_str))
                .or_else(|| item.get("model").and_then(Value::as_str)),
            _ => None,
        };
        if let Some(raw) = raw {
            push_model_id(out, raw);
        }
    }
}

fn push_model_id(out: &mut Vec<String>, raw: &str) {
    let id = raw.trim().trim_start_matches("models/").trim();
    if !id.is_empty() && !out.iter().any(|existing| existing == id) {
        out.push(id.to_string());
    }
}

fn probe_http_error(status: u16, body: &str, client_identity: ClientIdentity) -> String {
    let message = upstream_error_message(body);
    let mut out = format!("HTTP {status}：{message}");
    if status == 401 && message.to_ascii_lowercase().contains("unauthorized client") {
        out.push_str(match client_identity {
            ClientIdentity::Passthrough => {
                "。该供应商会校验客户端标识，请在「高级设置 → 客户端标识」选择 Codex 等客户端后重试"
            }
            _ => {
                "。该供应商不接受当前客户端标识，请在「高级设置 → 客户端标识」更换其他客户端后重试"
            }
        });
    }
    out
}

fn upstream_error_message(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return "上游未返回错误详情".to_string();
    }
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        let candidate = value
            .pointer("/error/message")
            .and_then(Value::as_str)
            .or_else(|| value.get("error").and_then(Value::as_str))
            .or_else(|| value.get("message").and_then(Value::as_str))
            .or_else(|| value.get("msg").and_then(Value::as_str));
        if let Some(message) = candidate.map(str::trim).filter(|text| !text.is_empty()) {
            return truncate(message, MAX_ERROR_CHARS);
        }
    }
    truncate(trimmed, MAX_ERROR_CHARS)
}

fn truncate(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let mut out: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

fn describe_transport_error(err: reqwest::Error) -> String {
    if err.is_timeout() {
        "请求超时".to_string()
    } else {
        format!("连接失败：{}", err.without_url())
    }
}

fn describe_fetch_models_error(err: reqwest::Error, timeout: Duration) -> String {
    if err.is_timeout() {
        format!(
            "请求超时：上游在 {} 秒内未返回模型列表，请检查网络、系统代理或 Base URL",
            timeout.as_secs()
        )
    } else {
        describe_transport_error(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unauthorized_client_error_suggests_client_identity() {
        let body = r#"{"error":{"message":"unauthorized client detected, contact support"},"type":"unauthorized_client_error"}"#;
        let passthrough = probe_http_error(401, body, ClientIdentity::Passthrough);
        assert!(passthrough.contains("HTTP 401"));
        assert!(passthrough.contains("客户端标识"));
        assert!(probe_http_error(401, body, ClientIdentity::Codex).contains("更换其他客户端"));
        let other = r#"{"error":{"message":"invalid api key"}}"#;
        assert!(!probe_http_error(401, other, ClientIdentity::Passthrough).contains("客户端标识"));
    }

    #[tokio::test]
    async fn test_model_retries_with_streaming_when_non_stream_is_rejected() {
        use axum::routing::post;
        use axum::Router;

        let app = Router::new().route(
            "/v1/chat/completions",
            post(|body: String| async move {
                if body.contains("\"stream\":true") {
                    (
                        axum::http::StatusCode::OK,
                        [("content-type", "text/event-stream")],
                        "data: [DONE]\n\n",
                    )
                } else {
                    (
                        axum::http::StatusCode::BAD_REQUEST,
                        [("content-type", "application/json")],
                        r#"{"error":{"message":"Non-stream chat request is currently not supported"}}"#,
                    )
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let client = Client::new();
        let settings = ProbeSettings {
            api_key: "test".into(),
            api_keys: vec!["test".into()],
            ..Default::default()
        };
        let result = test_model(
            &client,
            Protocol::OpenAi,
            &format!("http://{addr}/v1"),
            &settings,
            "demo-model",
        )
        .await
        .unwrap();
        assert!(result.ok, "streaming fallback should succeed: {result:?}");
        assert_eq!(result.status, Some(200));
    }

    #[test]
    fn detects_only_specific_non_stream_rejections() {
        assert!(non_stream_unsupported(
            reqwest::StatusCode::BAD_REQUEST,
            r#"{"error":{"message":"Non-stream chat request is currently not supported"}}"#
        ));
        assert!(!non_stream_unsupported(
            reqwest::StatusCode::BAD_REQUEST,
            r#"{"error":{"message":"invalid api key"}}"#
        ));
        assert!(!non_stream_unsupported(
            reqwest::StatusCode::UNAUTHORIZED,
            "Non-stream chat request is currently not supported"
        ));
    }
}
