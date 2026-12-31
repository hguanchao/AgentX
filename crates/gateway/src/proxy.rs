use std::time::{Duration, Instant};

use antx_config::AuthMode;
use antx_core::codec::{
    apply_extra_body, decode_request, decode_response, encode_request, encode_response,
    extract_upstream_error_message,
};
use antx_core::ir::Request;
use antx_core::routing::{select_provider, ProviderTarget};
use antx_core::Protocol;
use antx_usage::{SecurityRecord, UsageRecord};
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::affinity::{self, AffinityTarget};
use crate::client_identity::{apply_client_identity, request_user_agent};
use crate::subscription;
use crate::upstream::{
    json_response, proxy_error_response, read_non_stream_body, rewrite_same_protocol_response,
    send_upstream, stream_same_protocol_passthrough, stream_translated, PassthroughParams,
    StreamContext, StreamTranslateParams, UpstreamFailure,
};
use crate::{now_ms, AppState};

/// One inbound protocol request, normalized across protocol-specific routes.
struct ProxyCall {
    inbound: Protocol,
    model_override: Option<String>,
    force_stream: Option<bool>,
    gemini_sse: bool,
    raw: Bytes,
    agent: Option<String>,
    caller_user_agent: Option<String>,
}

impl ProxyCall {
    fn new(inbound: Protocol, headers: &HeaderMap, raw: Bytes) -> Self {
        Self {
            inbound,
            model_override: None,
            force_stream: None,
            gemini_sse: false,
            raw,
            agent: detect_agent(headers),
            caller_user_agent: request_user_agent(headers),
        }
    }
}

/// Entry for `POST /v1/chat/completions`.
pub async fn openai_chat(
    State(state): State<AppState>,
    headers: HeaderMap,
    raw: Bytes,
) -> Response {
    handle_proxy(state, ProxyCall::new(Protocol::OpenAi, &headers, raw)).await
}

/// Entry for `POST /v1/responses`.
pub async fn openai_responses(
    State(state): State<AppState>,
    headers: HeaderMap,
    raw: Bytes,
) -> Response {
    handle_proxy(state, ProxyCall::new(Protocol::Responses, &headers, raw)).await
}

/// Entry for `POST /v1/messages` (Anthropic Messages).
pub async fn anthropic_messages(
    State(state): State<AppState>,
    headers: HeaderMap,
    raw: Bytes,
) -> Response {
    handle_proxy(state, ProxyCall::new(Protocol::Anthropic, &headers, raw)).await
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
    let mut call = ProxyCall::new(Protocol::Gemini, &headers, raw);
    call.model_override = Some(model);
    call.force_stream = Some(stream_from_action);
    call.gemini_sse = stream_from_action && (params.alt.as_deref() == Some("sse") || accept_sse);
    handle_proxy(state, call).await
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

async fn handle_proxy(state: AppState, call: ProxyCall) -> Response {
    let ProxyCall {
        inbound,
        model_override,
        force_stream,
        gemini_sse,
        raw,
        agent,
        caller_user_agent,
    } = call;
    let mut value: Value = match serde_json::from_slice(&raw) {
        Ok(v) => v,
        Err(err) => {
            return proxy_error_response(
                inbound,
                StatusCode::BAD_REQUEST,
                &format!("invalid JSON request body: {err}"),
            );
        }
    };

    // Magpie puts a Gemini request's model into its body too, so route
    // decisions can read `body.model` like any API.
    if inbound == Protocol::Gemini {
        if let (Some(model), Some(obj)) = (model_override.as_deref(), value.as_object_mut()) {
            obj.insert("model".to_string(), Value::String(model.to_string()));
        }
    }

    let model_override_after: Option<String> = if inbound == Protocol::Gemini {
        value
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .map(str::to_string)
            .or_else(|| model_override.clone())
    } else {
        model_override.clone()
    };

    let mut req: Request = match decode_request(inbound, &value, model_override_after.as_deref()) {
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

    let mut cfg = state.config_snapshot().await;
    // Provider plugins are ordinary providers here: their virtual configs
    // point at the local plugin bridge on this gateway.
    let plugin_providers = crate::plugin_bridge::virtual_providers(&state).await;
    if !plugin_providers.is_empty() {
        cfg.providers.extend(plugin_providers);
    }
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

    let wire_bytes = serde_json::to_vec(&upstream_body)
        .map(|bytes| bytes.len())
        .unwrap_or(0);
    let security_record = match state.inner.security.inspect_request(
        &cfg.security,
        &target.provider.id,
        &mut upstream_body,
        wire_bytes,
    ) {
        crate::security::GuardOutcome::Allow(record) => record,
        crate::security::GuardOutcome::Block { record, message } => {
            record_blocked(
                RecordContext {
                    state: &state,
                    target: &target,
                    requested_model: &requested_model,
                    agent: agent.as_deref(),
                    account: None,
                    security: None,
                },
                req.stream,
                &message,
                &record,
            )
            .await;
            return proxy_error_response(inbound, StatusCode::FORBIDDEN, &message);
        }
    };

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
            let account_label = subscription_account_label(account);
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
                let mut headers = subscription::subscription_request_headers(
                    kind,
                    &token,
                    &target.provider.headers,
                );
                apply_client_identity(
                    &mut headers,
                    &target.provider.headers,
                    target.provider.client_identity,
                    caller_user_agent.as_deref(),
                );
                let try_body = upstream_body.clone();
                let started = Instant::now();
                let response = match send_upstream(
                    &state.inner.http,
                    &url,
                    &headers,
                    &try_body,
                    req.stream,
                    request_timeout,
                )
                .await
                {
                    Ok(response) => response,
                    Err(failure) => {
                        record_failure(
                            RecordContext {
                                state: &state,
                                target: &target,
                                requested_model: &requested_model,
                                agent: agent.as_deref(),
                                account: Some(account_label.as_str()),
                                security: security_record.clone(),
                            },
                            started,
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
                        agent: agent.clone(),
                        account: Some(account_label.clone()),
                        security: security_record.clone(),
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
                            RecordContext {
                                state: &state,
                                target: &target,
                                requested_model: &requested_model,
                                agent: agent.as_deref(),
                                account: Some(account_label.as_str()),
                                security: security_record.clone(),
                            },
                            started,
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
        let key_index = (start + offset) % keys.len();
        let key = keys[key_index];
        let account_label = api_key_account_label(&state, &target.provider.id, key, key_index + 1);
        let mut headers = wire_protocol.auth_headers_with(key, &target.provider.headers);
        apply_client_identity(
            &mut headers,
            &target.provider.headers,
            target.provider.client_identity,
            caller_user_agent.as_deref(),
        );
        let try_body = upstream_body.clone();
        let started = Instant::now();

        let response = match send_upstream(
            &state.inner.http,
            &url,
            &headers,
            &try_body,
            req.stream,
            request_timeout,
        )
        .await
        {
            Ok(response) => response,
            Err(failure) => {
                record_failure(
                    RecordContext {
                        state: &state,
                        target: &target,
                        requested_model: &requested_model,
                        agent: agent.as_deref(),
                        account: account_label.as_deref(),
                        security: security_record.clone(),
                    },
                    started,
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
                agent: agent.clone(),
                account: account_label.clone(),
                security: security_record.clone(),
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
                    RecordContext {
                        state: &state,
                        target: &target,
                        requested_model: &requested_model,
                        agent: agent.as_deref(),
                        account: account_label.as_deref(),
                        security: security_record.clone(),
                    },
                    started,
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
    agent: Option<String>,
    account: Option<String>,
    security: Option<SecurityRecord>,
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
        agent,
        account,
        security,
    } = ctx;
    if req.stream {
        let gemini_json_array = inbound == Protocol::Gemini && !gemini_sse;
        let stream_context = || StreamContext {
            target: target.clone(),
            requested_model: requested_model.to_string(),
            started,
            agent: agent.clone(),
            account: account.clone(),
            security: security.clone(),
            security_engine: state.inner.security.clone(),
        };
        let response = if is_passthrough {
            stream_same_protocol_passthrough(
                response,
                PassthroughParams {
                    protocol: target.provider.protocol,
                    gemini_json_array,
                    usage_store: state.inner.usage_store.clone(),
                    ctx: stream_context(),
                },
            )
        } else {
            stream_translated(
                response,
                StreamTranslateParams {
                    upstream_protocol: target.provider.protocol,
                    inbound_protocol: inbound,
                    gemini_json_array,
                    usage_store: state.inner.usage_store.clone(),
                    ctx: stream_context(),
                },
            )
        };
        return Ok(response);
    }

    let bytes = read_non_stream_body(response, request_timeout).await?;
    let bytes = state.inner.security.restore_json_bytes(&bytes);
    if is_passthrough {
        let (rewritten, usage) =
            rewrite_same_protocol_response(&bytes, target.provider.protocol, requested_model);
        record_success(
            RecordContext {
                state,
                target,
                requested_model,
                agent: agent.as_deref(),
                account: account.as_deref(),
                security,
            },
            started,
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
            record_success(
                RecordContext {
                    state,
                    target,
                    requested_model,
                    agent: agent.as_deref(),
                    account: account.as_deref(),
                    security,
                },
                started,
                usage,
            )
            .await;
            let out = encode_response(inbound, &ir_resp, requested_model);
            let bytes = serde_json::to_vec(&out).map_err(|_| UpstreamFailure::Transport {
                message: "failed to serialize response".into(),
                timeout: false,
            })?;
            let response = Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(bytes))
                .map_err(|_| UpstreamFailure::Transport {
                    message: "failed to build response".into(),
                    timeout: false,
                })?;
            Ok(response)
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

/// Attribution fields shared by every usage row written from the proxy.
struct RecordContext<'a> {
    state: &'a AppState,
    target: &'a ProviderTarget,
    requested_model: &'a str,
    agent: Option<&'a str>,
    account: Option<&'a str>,
    security: Option<SecurityRecord>,
}

async fn record_blocked(
    ctx: RecordContext<'_>,
    stream: bool,
    message: &str,
    security: &SecurityRecord,
) {
    let RecordContext {
        state,
        target,
        requested_model,
        agent,
        ..
    } = ctx;
    let record = UsageRecord {
        timestamp_ms: now_ms(),
        provider_id: target.provider.id.clone(),
        model: requested_model.to_string(),
        upstream_model: target.upstream_model.clone(),
        stream,
        status: StatusCode::FORBIDDEN.as_u16(),
        duration_ms: 0,
        prompt_tokens: 0,
        completion_tokens: 0,
        total_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        error: Some(message.to_string()),
        agent: agent.map(str::to_string),
        account: None,
        first_token_ms: None,
        security: Some(security.clone()),
    };
    if let Err(err) = state.inner.usage_store.append(&record).await {
        tracing::warn!(%err, "failed to persist blocked usage record");
    }
}

async fn record_success(ctx: RecordContext<'_>, started: Instant, usage: antx_core::ir::Usage) {
    let RecordContext {
        state,
        target,
        requested_model,
        agent,
        account,
        security,
    } = ctx;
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
        agent: agent.map(str::to_string),
        account: account.map(str::to_string),
        first_token_ms: None,
        security,
    };
    if let Err(err) = state.inner.usage_store.append(&record).await {
        tracing::warn!(%err, "failed to persist usage record");
    }
}

async fn record_failure(
    ctx: RecordContext<'_>,
    started: Instant,
    stream: bool,
    failure: &UpstreamFailure,
) {
    let RecordContext {
        state,
        target,
        requested_model,
        agent,
        account,
        security,
    } = ctx;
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
        agent: agent.map(str::to_string),
        account: account.map(str::to_string),
        first_token_ms: None,
        security,
    };
    if let Err(err) = state.inner.usage_store.append(&record).await {
        tracing::warn!(%err, "failed to persist failure usage record");
    }
}

/// 从请求头识别调用方 Agent，写入请求记录供用量页展示。
fn detect_agent(headers: &HeaderMap) -> Option<String> {
    let ua = headers
        .get(header::USER_AGENT)?
        .to_str()
        .ok()?
        .to_ascii_lowercase();
    let rules: [(&str, &str); 10] = [
        ("claude-cli", "Claude Code"),
        ("claude-code", "Claude Code"),
        ("codex", "Codex"),
        ("gemini-cli", "Gemini CLI"),
        ("gemini", "Gemini CLI"),
        ("qoder", "Qoder"),
        ("zcode", "ZCode"),
        ("workbuddy", "WorkBuddy"),
        ("pi-coding-agent", "Pi"),
        ("opencode", "OpenCode"),
    ];
    rules
        .iter()
        .find(|(needle, _)| ua.contains(needle))
        .map(|(_, name)| (*name).to_string())
}

fn subscription_account_label(account: &antx_config::AccountConfig) -> String {
    account
        .email
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let label = account.label.trim();
            (!label.is_empty()).then(|| label.to_string())
        })
        .unwrap_or_else(|| account.id.clone())
}

fn api_key_account_label(
    state: &AppState,
    provider_id: &str,
    key: &str,
    key_number: usize,
) -> Option<String> {
    if key.is_empty() {
        return None;
    }
    if provider_id.starts_with("plugin-") {
        let catalog = state.inner.plugins.providers().catalog();
        for provider in &catalog.providers {
            let prefix = format!("plugin-{}-", provider.id);
            if !provider_id.starts_with(&prefix) {
                continue;
            }
            if let Some(account) = provider.accounts.iter().find(|account| account.key == key) {
                let label = [
                    account.label.trim(),
                    account.account_id.trim(),
                    account.key.trim(),
                ]
                .into_iter()
                .find(|value| !value.is_empty());
                if let Some(label) = label {
                    return Some(label.to_string());
                }
            }
        }
    }
    Some(format!("密钥 #{key_number}"))
}
