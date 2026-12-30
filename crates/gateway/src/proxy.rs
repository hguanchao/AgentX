use std::time::{Duration, Instant};

use antx_config::AuthMode;
use antx_core::codec::{
    apply_extra_body, decode_request, decode_response, encode_request, encode_response,
    extract_upstream_error_message,
};
use antx_core::ir::Request;
use antx_core::routing::{select_provider, ProviderTarget};
use antx_core::Protocol;
use antx_usage::UsageRecord;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::affinity::{self, AffinityTarget};
use crate::subscription;
use crate::upstream::{
    json_response, proxy_error_response, read_non_stream_body, rewrite_same_protocol_response,
    send_upstream, stream_same_protocol_passthrough, stream_translated, StreamTranslateParams,
    UpstreamFailure,
};
use crate::{now_ms, AppState};

/// Entry for `POST /v1/chat/completions`.
pub async fn openai_chat(State(state): State<AppState>, raw: Bytes) -> Response {
    handle_proxy(state, Protocol::OpenAi, None, None, false, raw).await
}

/// Entry for `POST /v1/responses`.
pub async fn openai_responses(State(state): State<AppState>, raw: Bytes) -> Response {
    handle_proxy(state, Protocol::Responses, None, None, false, raw).await
}

/// Entry for `POST /v1/messages` (Anthropic Messages).
pub async fn anthropic_messages(State(state): State<AppState>, raw: Bytes) -> Response {
    handle_proxy(state, Protocol::Anthropic, None, None, false, raw).await
}

#[derive(Debug, Deserialize)]
pub struct GeminiPathParams {
    /// Accepts `alt=sse` or `key=...` query params on `streamGenerateContent`.
    pub alt: Option<String>,
}

/// Entry for `POST /v1beta/models/{model}:generateContent` or `:streamGenerateContent`.
pub async fn gemini_generate(
    State(state): State<AppState>,
    Path(model_action): Path<String>,
    headers: HeaderMap,
    Query(params): Query<GeminiPathParams>,
    raw: Bytes,
) -> Response {
    let (model, stream_from_action) = match parse_gemini_action(&model_action) {
        Ok(v) => v,
        Err(msg) => return proxy_error_response(Protocol::Gemini, StatusCode::BAD_REQUEST, &msg),
    };

    let accept_sse = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.contains("text/event-stream"))
        .unwrap_or(false);
    let sse_requested = stream_from_action && (params.alt.as_deref() == Some("sse") || accept_sse);

    handle_proxy(
        state,
        Protocol::Gemini,
        Some(model),
        Some(stream_from_action),
        sse_requested,
        raw,
    )
    .await
}

fn parse_gemini_action(path: &str) -> Result<(String, bool), String> {
    let clean = path.trim_start_matches("models/");
    if let Some(model) = clean.strip_suffix(":generateContent") {
        if model.is_empty() {
            return Err("Gemini model in path must not be empty".into());
        }
        return Ok((model.to_string(), false));
    }
    if let Some(model) = clean.strip_suffix(":streamGenerateContent") {
        if model.is_empty() {
            return Err("Gemini model in path must not be empty".into());
        }
        return Ok((model.to_string(), true));
    }
    Err(format!(
        "unsupported Gemini action `{path}`; expected `:generateContent` or `:streamGenerateContent`"
    ))
}

/// Simple `/v1/messages/count_tokens` approximation so Anthropic-compatible
/// clients can preflight context size even when upstream has no count API.
pub async fn anthropic_count_tokens(raw: Bytes) -> Response {
    let estimate = match serde_json::from_slice::<Value>(&raw) {
        Ok(v) => {
            let serialized = serde_json::to_string(&v).unwrap_or_default();
            (serialized.chars().count() / 4).max(1) as u64
        }
        Err(_) => 1,
    };
    json_response(StatusCode::OK, &json!({ "input_tokens": estimate }))
}

async fn handle_proxy(
    state: AppState,
    inbound: Protocol,
    model_override: Option<String>,
    force_stream: Option<bool>,
    gemini_sse: bool,
    raw: Bytes,
) -> Response {
    let value: Value = match serde_json::from_slice(&raw) {
        Ok(v) => v,
        Err(err) => {
            return proxy_error_response(
                inbound,
                StatusCode::BAD_REQUEST,
                &format!("invalid JSON request body: {err}"),
            );
        }
    };

    let model_override_ref = model_override.as_deref();
    let mut req: Request = match decode_request(inbound, &value, model_override_ref) {
        Ok(req) => req,
        Err(err) => {
            return proxy_error_response(inbound, StatusCode::BAD_REQUEST, &err.to_string())
        }
    };
    if let Some(stream_flag) = force_stream {
        req.stream = stream_flag;
    }

    if req.model.trim().is_empty() {
        return proxy_error_response(
            inbound,
            StatusCode::BAD_REQUEST,
            "`model` must not be empty",
        );
    }
    if req.messages.is_empty() {
        return proxy_error_response(
            inbound,
            StatusCode::BAD_REQUEST,
            "messages/input must not be empty",
        );
    }

    let session_key = affinity::session_key(inbound, &value, &req);

    let cfg = state.config_snapshot().await;
    let endpoints: Vec<_> = cfg.providers.iter().map(|p| p.to_endpoint()).collect();
    let request_timeout = Duration::from_secs(cfg.gateway.request_timeout_secs.max(5));

    let target = match select_provider(&endpoints, &req.model) {
        Ok(target) => target,
        Err(_) => {
            return proxy_error_response(
                inbound,
                StatusCode::SERVICE_UNAVAILABLE,
                "no enabled provider is configured in AntX",
            );
        }
    };
    let Some(provider_cfg) = cfg.providers.iter().find(|p| p.id == target.provider.id) else {
        return proxy_error_response(
            inbound,
            StatusCode::SERVICE_UNAVAILABLE,
            "selected provider is not configured in AntX",
        );
    };
    let requested_model = req.model.clone();
    let mut last_failure: Option<UpstreamFailure> = None;

    // Map explicit cache intent across protocols: an Anthropic request asking
    // for prompt caching becomes an OpenAI/Responses prompt_cache_key derived
    // from the conversation's stable session key. Only OpenAI-hosted Chat is
    // eligible because third-party OpenAI-compatible APIs may reject the field.
    if req.prompt_cache_key.is_none()
        && req.cache_control_requested
        && supports_openai_prompt_cache_key(&target.provider)
    {
        req.prompt_cache_key = session_key.clone();
    }

    // Fast path: same-protocol requests preserve unmodeled fields verbatim
    // (images, thinking signatures, cache_control, reasoning config, etc.).
    let is_passthrough = inbound == target.provider.protocol;
    let (url, mut upstream_body) = if is_passthrough {
        let mut obj: Map<String, Value> = value.as_object().cloned().unwrap_or_default();
        match target.provider.protocol {
            Protocol::OpenAi => {
                obj.insert(
                    "model".to_string(),
                    Value::String(target.upstream_model.clone()),
                );
                if req.stream {
                    let opts = obj
                        .entry("stream_options")
                        .or_insert_with(|| Value::Object(Map::new()));
                    if let Some(o) = opts.as_object_mut() {
                        o.entry("include_usage").or_insert(Value::Bool(true));
                    }
                }
            }
            Protocol::Responses | Protocol::Anthropic => {
                obj.insert(
                    "model".to_string(),
                    Value::String(target.upstream_model.clone()),
                );
            }
            Protocol::Gemini => {
                // Gemini takes the model from the URL path rather than the body.
                obj.remove("model");
            }
        }
        let mut url = target.provider.protocol.generation_url(
            &target.provider.base_url,
            &target.upstream_model,
            req.stream,
        );
        if target.provider.protocol == Protocol::Gemini && req.stream {
            url = append_query_param(&url, "alt", "sse");
        }
        (url, Value::Object(obj))
    } else {
        let mut upstream_req = req.clone();
        upstream_req.model = target.upstream_model.clone();
        upstream_req.stream = req.stream;
        let mut url = target.provider.protocol.generation_url(
            &target.provider.base_url,
            &target.upstream_model,
            req.stream,
        );
        if target.provider.protocol == Protocol::Gemini && req.stream {
            url = append_query_param(&url, "alt", "sse");
        }
        let body = encode_request(target.provider.protocol, &upstream_req);
        (url, body)
    };
    apply_extra_body(&mut upstream_body, &target.provider.extra_body);

    let wire_protocol = target.provider.protocol;

    if provider_cfg.auth_mode == AuthMode::Subscription {
        let Some(kind) = provider_cfg.subscription_kind else {
            return failure_to_response(inbound, service_unavailable("供应商未配置订阅类型"));
        };
        let accounts: Vec<_> = provider_cfg
            .accounts
            .iter()
            .filter(|account| account.enabled)
            .collect();
        if accounts.is_empty() {
            return failure_to_response(
                inbound,
                service_unavailable("订阅供应商暂无可用账号，请先在「供应商」页登录并启用账号"),
            );
        }
        let affinity_key = session_key
            .as_deref()
            .map(|key| affinity::map_key(&provider_cfg.id, key));
        let preferred = affinity_key
            .as_deref()
            .and_then(|key| state.preferred_affinity(key));
        let start = match preferred {
            Some(AffinityTarget::Account { id }) => accounts
                .iter()
                .position(|account| account.id == id)
                .unwrap_or_else(|| state.next_account_start(&provider_cfg.id, accounts.len())),
            _ => state.next_account_start(&provider_cfg.id, accounts.len()),
        };
        'accounts: for offset in 0..accounts.len() {
            let account = accounts[(start + offset) % accounts.len()];
            let mut token = match subscription::ensure_access_token(
                &state,
                &provider_cfg.id,
                &account.id,
                None,
            )
            .await
            {
                Ok(token) => token,
                Err(message) => {
                    tracing::warn!(provider = %provider_cfg.id, account = %account.id, %message, "subscription token unavailable");
                    if let Some(key) = &affinity_key {
                        state.forget_affinity(key);
                    }
                    last_failure = Some(service_unavailable(message));
                    if offset + 1 < accounts.len() {
                        continue 'accounts;
                    }
                    break 'accounts;
                }
            };
            let mut refreshed_once = false;
            loop {
                let headers = subscription::subscription_request_headers(
                    kind,
                    &token,
                    &target.provider.headers,
                );
                let started = Instant::now();
                let response = match send_upstream(
                    &state.inner.http,
                    &url,
                    &headers,
                    &upstream_body,
                    req.stream,
                    request_timeout,
                )
                .await
                {
                    Ok(response) => response,
                    Err(failure) => {
                        record_failure(
                            &state,
                            &target,
                            started,
                            &requested_model,
                            req.stream,
                            &failure,
                        )
                        .await;
                        if failure.raw_status() == 401 && !refreshed_once {
                            refreshed_once = true;
                            match subscription::ensure_access_token(
                                &state,
                                &provider_cfg.id,
                                &account.id,
                                Some(&token.access_token),
                            )
                            .await
                            {
                                Ok(fresh) => {
                                    token = fresh;
                                    continue;
                                }
                                Err(message) => {
                                    tracing::warn!(provider = %provider_cfg.id, account = %account.id, %message, "subscription token refresh after 401 failed");
                                }
                            }
                        }
                        let status = failure.raw_status();
                        if status != 0 {
                            subscription::record_upstream_failure(
                                &state,
                                &provider_cfg.id,
                                &account.id,
                                Some(status),
                                &failure.summary(),
                            )
                            .await;
                        }
                        if should_try_next_key(&failure) {
                            if let Some(key) = &affinity_key {
                                state.forget_affinity(key);
                            }
                            last_failure = Some(failure);
                            if offset + 1 < accounts.len() {
                                continue 'accounts;
                            }
                            break 'accounts;
                        }
                        if !failure.is_retriable() {
                            return failure_to_response(inbound, failure);
                        }
                        if let Some(key) = &affinity_key {
                            state.forget_affinity(key);
                        }
                        last_failure = Some(failure);
                        break 'accounts;
                    }
                };

                match finalize_success(
                    SuccessContext {
                        state: &state,
                        inbound,
                        target: &target,
                        requested_model: &requested_model,
                        req: &req,
                        is_passthrough,
                        gemini_sse,
                        request_timeout,
                        started,
                    },
                    response,
                )
                .await
                {
                    Ok(response) => {
                        if let Some(key) = &affinity_key {
                            state.remember_affinity(
                                key.clone(),
                                AffinityTarget::Account {
                                    id: account.id.clone(),
                                },
                            );
                        }
                        subscription::mark_account_success(&state, &provider_cfg.id, &account.id)
                            .await;
                        return response;
                    }
                    Err(failure) => {
                        record_failure(
                            &state,
                            &target,
                            started,
                            &requested_model,
                            req.stream,
                            &failure,
                        )
                        .await;
                        subscription::record_upstream_failure(
                            &state,
                            &provider_cfg.id,
                            &account.id,
                            None,
                            &failure.summary(),
                        )
                        .await;
                        if let Some(key) = &affinity_key {
                            state.forget_affinity(key);
                        }
                        last_failure = Some(failure);
                        break 'accounts;
                    }
                }
            }
        }
        return match last_failure {
            Some(failure) => failure_to_response(inbound, failure),
            None => proxy_error_response(
                inbound,
                StatusCode::BAD_GATEWAY,
                "subscription request failed",
            ),
        };
    }

    let keys: Vec<&str> = if target.provider.api_keys.is_empty() {
        vec![""]
    } else {
        target
            .provider
            .api_keys
            .iter()
            .map(String::as_str)
            .collect()
    };
    let affinity_key = session_key
        .as_deref()
        .map(|key| affinity::map_key(&target.provider.id, key));
    let preferred = affinity_key
        .as_deref()
        .and_then(|key| state.preferred_affinity(key));
    let start = match preferred {
        Some(AffinityTarget::ApiKey { fingerprint }) => keys
            .iter()
            .position(|key| affinity::key_fingerprint(key) == fingerprint)
            .unwrap_or_else(|| state.next_key_start(&target.provider.id, keys.len())),
        _ => state.next_key_start(&target.provider.id, keys.len()),
    };

    'keys: for offset in 0..keys.len() {
        let key = keys[(start + offset) % keys.len()];
        let headers = wire_protocol.auth_headers_with(key, &target.provider.headers);
        let started = Instant::now();

        let response = match send_upstream(
            &state.inner.http,
            &url,
            &headers,
            &upstream_body,
            req.stream,
            request_timeout,
        )
        .await
        {
            Ok(response) => response,
            Err(failure) => {
                record_failure(
                    &state,
                    &target,
                    started,
                    &requested_model,
                    req.stream,
                    &failure,
                )
                .await;
                if offset + 1 < keys.len() && should_try_next_key(&failure) {
                    if let Some(key) = &affinity_key {
                        state.forget_affinity(key);
                    }
                    continue;
                }
                if !failure.is_retriable() {
                    return failure_to_response(inbound, failure);
                }
                if let Some(key) = &affinity_key {
                    state.forget_affinity(key);
                }
                last_failure = Some(failure);
                break 'keys;
            }
        };

        match finalize_success(
            SuccessContext {
                state: &state,
                inbound,
                target: &target,
                requested_model: &requested_model,
                req: &req,
                is_passthrough,
                gemini_sse,
                request_timeout,
                started,
            },
            response,
        )
        .await
        {
            Ok(response) => {
                if let Some(affinity_key) = &affinity_key {
                    state.remember_affinity(
                        affinity_key.clone(),
                        AffinityTarget::ApiKey {
                            fingerprint: affinity::key_fingerprint(key),
                        },
                    );
                }
                return response;
            }
            Err(failure) => {
                record_failure(
                    &state,
                    &target,
                    started,
                    &requested_model,
                    req.stream,
                    &failure,
                )
                .await;
                if let Some(key) = &affinity_key {
                    state.forget_affinity(key);
                }
                last_failure = Some(failure);
                break 'keys;
            }
        }
    }

    match last_failure {
        Some(failure) => failure_to_response(inbound, failure),
        None => proxy_error_response(inbound, StatusCode::BAD_GATEWAY, "upstream request failed"),
    }
}

struct SuccessContext<'a> {
    state: &'a AppState,
    inbound: Protocol,
    target: &'a ProviderTarget,
    requested_model: &'a str,
    req: &'a Request,
    is_passthrough: bool,
    gemini_sse: bool,
    request_timeout: Duration,
    started: Instant,
}

async fn finalize_success(
    ctx: SuccessContext<'_>,
    response: reqwest::Response,
) -> Result<Response, UpstreamFailure> {
    let SuccessContext {
        state,
        inbound,
        target,
        requested_model,
        req,
        is_passthrough,
        gemini_sse,
        request_timeout,
        started,
    } = ctx;
    if req.stream {
        if is_passthrough {
            return Ok(stream_same_protocol_passthrough(
                response,
                target.provider.protocol,
                requested_model.to_string(),
                target.clone(),
                started,
                state.inner.usage_store.clone(),
                inbound == Protocol::Gemini && !gemini_sse,
            ));
        }
        return Ok(stream_translated(
            response,
            StreamTranslateParams {
                upstream_protocol: target.provider.protocol,
                inbound_protocol: inbound,
                requested_model: requested_model.to_string(),
                target: target.clone(),
                started,
                usage_store: state.inner.usage_store.clone(),
                gemini_json_array: inbound == Protocol::Gemini && !gemini_sse,
            },
        ));
    }

    let bytes = read_non_stream_body(response, request_timeout).await?;
    if is_passthrough {
        let (rewritten, usage) =
            rewrite_same_protocol_response(&bytes, target.provider.protocol, requested_model);
        record_success(
            state,
            target,
            started,
            requested_model,
            usage.unwrap_or_default(),
        )
        .await;
        let body = rewritten.unwrap_or_else(|| bytes.to_vec());
        let response = Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .map_err(|_| UpstreamFailure::Transport {
                message: "failed to build response".into(),
                timeout: false,
            })?;
        return Ok(response);
    }

    let decoded = serde_json::from_slice::<Value>(&bytes)
        .map_err(|e| e.to_string())
        .and_then(|v| decode_response(target.provider.protocol, &v).map_err(|e| e.to_string()));
    match decoded {
        Ok(ir_resp) => {
            let usage = ir_resp.usage;
            record_success(state, target, started, requested_model, usage).await;
            let out = encode_response(inbound, &ir_resp, requested_model);
            Ok(json_response(StatusCode::OK, &out))
        }
        Err(err_msg) => Err(UpstreamFailure::Transport {
            message: format!("upstream returned undecodable response: {err_msg}"),
            timeout: false,
        }),
    }
}

fn service_unavailable(message: impl Into<String>) -> UpstreamFailure {
    let body = serde_json::to_vec(&json!({ "error": message.into() }))
        .unwrap_or_else(|_| b"{\"error\":\"service unavailable\"}".to_vec());
    UpstreamFailure::Http {
        status: StatusCode::SERVICE_UNAVAILABLE,
        body: Bytes::from(body),
    }
}

/// Auth/rate/transient failures that justify trying the next key in the pool.
fn should_try_next_key(failure: &UpstreamFailure) -> bool {
    match failure {
        UpstreamFailure::Transport { .. } => true,
        UpstreamFailure::Http { status, .. } => {
            matches!(status.as_u16(), 401 | 403 | 408 | 409 | 425 | 429) || status.is_server_error()
        }
    }
}

fn failure_to_response(inbound: Protocol, failure: UpstreamFailure) -> Response {
    match failure {
        UpstreamFailure::Transport { message, timeout } => {
            let code = if timeout {
                StatusCode::GATEWAY_TIMEOUT
            } else {
                StatusCode::BAD_GATEWAY
            };
            proxy_error_response(inbound, code, &message)
        }
        UpstreamFailure::Http { status, body } => {
            let msg = extract_upstream_error_message(&body);
            proxy_error_response(inbound, status, &msg)
        }
    }
}

fn append_query_param(url: &str, key: &str, value: &str) -> String {
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}{key}={value}")
}

fn supports_openai_prompt_cache_key(provider: &antx_core::routing::ProviderEndpoint) -> bool {
    match provider.protocol {
        Protocol::Responses => true,
        Protocol::OpenAi => {
            let authority = provider
                .base_url
                .split_once("://")
                .map(|(_, rest)| rest)
                .unwrap_or(provider.base_url.as_str())
                .split('/')
                .next()
                .unwrap_or_default();
            let host = authority
                .rsplit('@')
                .next()
                .unwrap_or(authority)
                .split(':')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            host == "openai.com" || host.ends_with(".openai.com")
        }
        _ => false,
    }
}

async fn record_success(
    state: &AppState,
    target: &ProviderTarget,
    started: Instant,
    requested_model: &str,
    usage: antx_core::ir::Usage,
) {
    let record = UsageRecord {
        timestamp_ms: now_ms(),
        provider_id: target.provider.id.clone(),
        model: requested_model.to_string(),
        upstream_model: target.upstream_model.clone(),
        stream: false,
        status: StatusCode::OK.as_u16(),
        duration_ms: started.elapsed().as_millis() as u64,
        prompt_tokens: usage.prompt_tokens,
        completion_tokens: usage.completion_tokens,
        total_tokens: usage.total_tokens,
        cache_read_tokens: usage.cache_read_tokens,
        cache_write_tokens: usage.cache_write_tokens,
        error: None,
    };
    if let Err(err) = state.inner.usage_store.append(&record).await {
        tracing::warn!(%err, "failed to persist usage record");
    }
}

async fn record_failure(
    state: &AppState,
    target: &ProviderTarget,
    started: Instant,
    requested_model: &str,
    stream: bool,
    failure: &UpstreamFailure,
) {
    tracing::warn!(provider = %target.provider.id, error = %failure.summary(), "upstream attempt failed");
    let record = UsageRecord {
        timestamp_ms: now_ms(),
        provider_id: target.provider.id.clone(),
        model: requested_model.to_string(),
        upstream_model: target.upstream_model.clone(),
        stream,
        status: failure.raw_status(),
        duration_ms: started.elapsed().as_millis() as u64,
        prompt_tokens: 0,
        completion_tokens: 0,
        total_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        error: Some(failure.error_message()),
    };
    if let Err(err) = state.inner.usage_store.append(&record).await {
        tracing::warn!(%err, "failed to persist failure usage record");
    }
}
