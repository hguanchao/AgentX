use std::time::{Duration, Instant};

use agentx_config::{AuthMode, RouteGroupStrategy};
use agentx_core::codec::{
    apply_extra_body, decode_request, decode_response, encode_request, encode_response,
    extract_upstream_error_message,
};
use agentx_core::ir::Request;
use agentx_core::routing::{select_group_candidates, select_provider_candidates, ProviderTarget};
use agentx_core::Protocol;
use agentx_usage::SecurityRecord;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::affinity::{self, AffinityTarget};
use crate::client_identity::{apply_client_identity, request_user_agent};
use crate::route_trace::{RouteAttempt, RouteTrace};
use crate::subscription;
use crate::upstream::{
    json_response, proxy_error_response, read_non_stream_body, rewrite_same_protocol_response,
    send_upstream, stream_same_protocol_passthrough, stream_translated, PassthroughParams,
    StreamContext, StreamTranslateParams, UpstreamFailure,
};
use crate::AppState;

mod record;
use record::{
    api_key_account_label, detect_agent, record_blocked, record_failure, record_success,
    subscription_account_label, RecordContext,
};

/// One inbound protocol request, normalized across protocol-specific routes.
struct ProxyCall {
    inbound: Protocol,
    model_override: Option<String>,
    force_stream: Option<bool>,
    gemini_sse: bool,
    raw: Bytes,
    agent: Option<String>,
    caller_user_agent: Option<String>,
    inbound_headers: Vec<agentx_usage::HeaderEntry>,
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
            inbound_headers: crate::diagnostics::header_entries(headers),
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

/// 收集一次逻辑请求的路由尝试并写入内存中的最近路由记录。
struct RouteTraceRecorder<'a> {
    state: &'a AppState,
    requested_model: &'a str,
    agent: Option<&'a str>,
    inbound: Protocol,
    stream: bool,
    started: Instant,
    timestamp_ms: i64,
    attempts: Vec<RouteAttempt>,
}

impl<'a> RouteTraceRecorder<'a> {
    fn new(
        state: &'a AppState,
        requested_model: &'a str,
        agent: Option<&'a str>,
        inbound: Protocol,
        stream: bool,
    ) -> Self {
        Self {
            state,
            requested_model,
            agent,
            inbound,
            stream,
            started: Instant::now(),
            timestamp_ms: crate::now_ms(),
            attempts: Vec::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_attempt(
        &mut self,
        provider_id: &str,
        provider_name: &str,
        model: &str,
        protocol: Protocol,
        ok: bool,
        status: Option<u16>,
        error: Option<String>,
        latency_ms: u64,
    ) {
        self.attempts.push(RouteAttempt {
            provider_id: provider_id.to_string(),
            provider_name: provider_name.to_string(),
            model: model.to_string(),
            protocol: protocol.as_str().to_string(),
            ok,
            status,
            error,
            latency_ms,
        });
    }

    fn finish(mut self, ok: bool, status: Option<u16>, error: Option<String>) {
        let trace = RouteTrace {
            id: format!("rt-{}", uuid::Uuid::new_v4().simple()),
            timestamp_ms: self.timestamp_ms,
            requested_model: self.requested_model.to_string(),
            agent: self.agent.map(str::to_string),
            inbound_protocol: self.inbound.as_str().to_string(),
            stream: self.stream,
            attempts: std::mem::take(&mut self.attempts),
            ok,
            status,
            error,
            total_ms: self.started.elapsed().as_millis() as u64,
        };
        self.state.record_route_trace(trace);
    }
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
        inbound_headers,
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
    let plugin_providers = crate::plugin_bridge::virtual_providers_with_config(&state, &cfg).await;
    if !plugin_providers.is_empty() {
        cfg.providers.extend(plugin_providers);
    }
    let endpoints: Vec<_> = cfg
        .providers
        .iter()
        .filter(|provider| provider.enabled)
        .map(|provider| provider.to_endpoint())
        .collect();
    let request_timeout = Duration::from_secs(cfg.gateway.request_timeout_secs.max(5));
    let mut trace = RouteTraceRecorder::new(
        &state,
        &req.model,
        agent.as_deref(),
        inbound,
        req.stream,
    );

    let targets = if let Some(group) = cfg
        .route_groups
        .iter()
        .find(|group| group.enabled && group.matches_model(&req.model))
    {
        let mut targets = select_group_candidates(&endpoints, &group.candidates);
        if targets.is_empty() {
            let message = format!(
                "路由组「{}」没有可用候选，请检查候选供应商是否已启用",
                group.name.trim()
            );
            trace.finish(false, Some(503), Some(message.clone()));
            return proxy_error_response(inbound, StatusCode::SERVICE_UNAVAILABLE, &message);
        }
        if group.strategy == RouteGroupStrategy::RoundRobin && targets.len() > 1 {
            let start = state.next_group_start(&group.id, targets.len());
            targets.rotate_left(start);
        }
        targets.retain(|target| {
            !state.is_model_delisted(&target.provider.id, &target.upstream_model)
        });
        if targets.is_empty() {
            let message = format!(
                "路由组「{}」的候选模型均已被临时下架，没有可用候选，请更换模型或稍后重试",
                group.name.trim()
            );
            trace.finish(false, Some(503), Some(message.clone()));
            return proxy_error_response(inbound, StatusCode::SERVICE_UNAVAILABLE, &message);
        }
        targets
    } else {
        match select_provider_candidates(&endpoints, &req.model) {
            Ok(mut targets) => {
                targets.retain(|target| {
                    !state.is_model_delisted(&target.provider.id, &target.upstream_model)
                });
                if targets.is_empty() {
                    let message = format!(
                        "模型「{}」已被临时下架（上游提示模型不存在或已废弃），请更换模型或稍后重试",
                        req.model
                    );
                    trace.finish(false, Some(503), Some(message.clone()));
                    return proxy_error_response(inbound, StatusCode::SERVICE_UNAVAILABLE, &message);
                }
                targets
            }
            Err(_) => {
                let message = "no enabled provider is configured in AgentX";
                trace.finish(false, Some(503), Some(message.to_string()));
                return proxy_error_response(inbound, StatusCode::SERVICE_UNAVAILABLE, message);
            }
        }
    };
    // Prefer providers with a non-resting credential; resting providers stay
    // in the chain as a last resort so single-provider setups keep working.
    let mut healthy_targets = Vec::new();
    let mut resting_targets = Vec::new();
    for target in targets {
        if target_has_available_credential(&state, &cfg, &target) {
            healthy_targets.push(target);
        } else {
            resting_targets.push(target);
        }
    }
    healthy_targets.extend(resting_targets);

    let mut last_failure: Option<UpstreamFailure> = None;
    for target in healthy_targets {
        let Some(provider_cfg) = cfg.providers.iter().find(|p| p.id == target.provider.id) else {
            continue;
        };
        let attempt_started = Instant::now();
        match proxy_with_provider(
            state.clone(),
            &cfg,
            provider_cfg,
            &target,
            inbound,
            gemini_sse,
            caller_user_agent.clone(),
            agent.clone(),
            inbound_headers.clone(),
            session_key.clone(),
            &req,
            &value,
            request_timeout,
        )
        .await
        {
            Ok(response) => {
                let status = response.status().as_u16();
                let ok = response.status().is_success();
                let error = (!ok).then(|| format!("HTTP {status}"));
                if ok {
                    // 模型恢复可用后立即撤销临时下架，避免误伤。
                    state.restore_delisted_model(&target.provider.id, &target.upstream_model);
                }
                trace.push_attempt(
                    &target.provider.id,
                    &provider_cfg.name,
                    &target.upstream_model,
                    target.protocol,
                    ok,
                    Some(status),
                    error.clone(),
                    attempt_started.elapsed().as_millis() as u64,
                );
                trace.finish(ok, Some(status), error);
                return response;
            }
            Err(failure) => {
                let status = failure.raw_status();
                let summary = failure.summary();
                trace.push_attempt(
                    &target.provider.id,
                    &provider_cfg.name,
                    &target.upstream_model,
                    target.protocol,
                    false,
                    (status != 0).then_some(status),
                    Some(summary.clone()),
                    attempt_started.elapsed().as_millis() as u64,
                );
                // 模型不存在/已废弃时尝试下一个候选；该模型已在 record_failure 中临时下架。
                if should_try_next_key(&failure)
                    || crate::model_status::detect_model_deprecation(&failure).is_some()
                {
                    last_failure = Some(failure);
                    continue;
                }
                trace.finish(false, (status != 0).then_some(status), Some(summary));
                return failure_to_response(inbound, failure);
            }
        }
    }

    match last_failure {
        Some(failure) => {
            let status = failure.raw_status();
            trace.finish(
                false,
                (status != 0).then_some(status),
                Some(failure.summary()),
            );
            failure_to_response(inbound, failure)
        }
        None => {
            let message = "no enabled provider is configured in AgentX";
            trace.finish(false, Some(503), Some(message.to_string()));
            proxy_error_response(inbound, StatusCode::SERVICE_UNAVAILABLE, message)
        }
    }
}

fn target_has_available_credential(
    state: &AppState,
    cfg: &agentx_config::AppConfig,
    target: &ProviderTarget,
) -> bool {
    let Some(provider) = cfg.providers.iter().find(|p| p.id == target.provider.id) else {
        return false;
    };
    if provider.auth_mode == AuthMode::Subscription {
        let accounts: Vec<_> = provider
            .accounts
            .iter()
            .filter(|account| account.enabled)
            .collect();
        if accounts.is_empty() {
            return false;
        }
        return !accounts.iter().all(|account| {
            state.credential_is_resting(&crate::resting::account_rest_id(&provider.id, &account.id))
        });
    }
    if provider.api_keys.is_empty() {
        return !state.credential_is_resting(&crate::resting::key_rest_id(&provider.id, ""));
    }
    !provider
        .api_keys
        .iter()
        .all(|key| state.credential_is_resting(&crate::resting::key_rest_id(&provider.id, key)))
}

#[allow(clippy::too_many_arguments)]
async fn proxy_with_provider(
    state: AppState,
    cfg: &agentx_config::AppConfig,
    provider_cfg: &agentx_config::ProviderConfig,
    target: &ProviderTarget,
    inbound: Protocol,
    gemini_sse: bool,
    caller_user_agent: Option<String>,
    agent: Option<String>,
    inbound_headers: Vec<agentx_usage::HeaderEntry>,
    session_key: Option<String>,
    original_req: &Request,
    original_value: &Value,
    request_timeout: Duration,
) -> Result<Response, UpstreamFailure> {
    let mut req = original_req.clone();
    let value = original_value.clone();
    let requested_model = req.model.clone();
    let reasoning_effort = req
        .reasoning
        .as_ref()
        .and_then(|reasoning| reasoning.effective_effort());
    let mut vision_rewritten = false;
    if crate::capabilities::vision::request_needs_fallback(
        cfg,
        provider_cfg,
        &requested_model,
        &req,
    ) {
        if let Err(err) = crate::capabilities::vision::replace_images(&state, cfg, &mut req).await {
            return Ok(proxy_error_response(inbound, err.status, &err.message));
        }
        vision_rewritten = true;
    }
    let mut last_failure: Option<UpstreamFailure> = None;

    // Map explicit cache intent across protocols: an Anthropic request asking
    // for prompt caching becomes an OpenAI/Responses prompt_cache_key derived
    // from the conversation's stable session key. Only OpenAI-hosted Chat is
    // eligible because third-party OpenAI-compatible APIs may reject the field.
    if req.prompt_cache_key.is_none()
        && req.cache_control_requested
        && supports_openai_prompt_cache_key(target.protocol, &target.base_url)
    {
        req.prompt_cache_key = session_key.clone();
    }

    // Fast path: same-protocol requests preserve unmodeled fields verbatim
    // (images, thinking signatures, cache_control, reasoning config, etc.).
    let is_passthrough = inbound == target.protocol && !vision_rewritten;
    let (url, mut upstream_body) = if is_passthrough {
        // Reuse the parsed request body directly instead of deep-cloning the
        // whole JSON tree for every same-protocol request.
        let mut body = value;
        if !body.is_object() {
            body = Value::Object(Map::new());
        }
        if let Some(obj) = body.as_object_mut() {
            match target.protocol {
                Protocol::OpenAi => {
                    obj.insert(
                        "model".to_string(),
                        Value::String(target.upstream_model.clone()),
                    );
                    if req.stream {
                        let opts = obj
                            .entry("stream_options".to_string())
                            .or_insert_with(|| Value::Object(Map::new()));
                        if let Some(o) = opts.as_object_mut() {
                            o.entry("include_usage".to_string())
                                .or_insert(Value::Bool(true));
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
        }
        let mut url =
            target
                .protocol
                .generation_url(&target.base_url, &target.upstream_model, req.stream);
        if target.protocol == Protocol::Gemini && req.stream {
            url = append_query_param(&url, "alt", "sse");
        }
        (url, body)
    } else {
        let mut upstream_req = req.clone();
        upstream_req.model = target.upstream_model.clone();
        upstream_req.stream = req.stream;
        let mut url =
            target
                .protocol
                .generation_url(&target.base_url, &target.upstream_model, req.stream);
        if target.protocol == Protocol::Gemini && req.stream {
            url = append_query_param(&url, "alt", "sse");
        }
        let body = encode_request(target.protocol, &upstream_req);
        (url, body)
    };
    apply_extra_body(&mut upstream_body, &target.provider.extra_body);
    crate::optional_fields::drop_cached_unsupported_fields(
        &state,
        &provider_cfg.id,
        target.protocol,
        &mut upstream_body,
    );

    // Security metrics serialize the body themselves when code protection is
    // active; avoid serializing every request twice just to measure its size.
    let security_record = match state.inner.security.inspect_request(
        &cfg.security,
        &target.provider.id,
        &mut upstream_body,
        0,
    ) {
        crate::security::GuardOutcome::Allow(record) => record,
        crate::security::GuardOutcome::Block { record, message } => {
            let diagnostics = crate::diagnostics::build_request_diagnostics(
                &inbound_headers,
                &url,
                &[],
                &upstream_body,
                req.stream,
            );
            record_blocked(
                RecordContext {
                    state: &state,
                    target,
                    inbound_protocol: inbound,
                    requested_model: &requested_model,
                    agent: agent.as_deref(),
                    account: None,
                    reasoning_effort: reasoning_effort.as_deref(),
                    security: None,
                },
                req.stream,
                &message,
                &record,
                diagnostics,
            )
            .await;
            return Ok(proxy_error_response(
                inbound,
                StatusCode::FORBIDDEN,
                &message,
            ));
        }
    };

    let wire_protocol = target.protocol;

    if provider_cfg.auth_mode == AuthMode::Subscription {
        let Some(kind) = provider_cfg.subscription_kind else {
            return Err(service_unavailable("供应商未配置订阅类型"));
        };
        let accounts: Vec<_> = provider_cfg
            .accounts
            .iter()
            .filter(|account| account.enabled)
            .collect();
        if accounts.is_empty() {
            return Err(service_unavailable(
                "订阅供应商暂无可用账号，请先在「供应商」页登录并启用账号",
            ));
        }
        let affinity_key = session_key
            .as_deref()
            .map(|key| affinity::map_key(&provider_cfg.id, key));
        let preferred_index = match affinity_key
            .as_deref()
            .and_then(|key| state.preferred_affinity(key))
        {
            Some(AffinityTarget::Account { id }) => {
                accounts.iter().position(|account| account.id == id)
            }
            _ => None,
        };
        let start = preferred_index
            .unwrap_or_else(|| state.next_account_start(&provider_cfg.id, accounts.len()));
        let rest_ids: Vec<String> = accounts
            .iter()
            .map(|account| crate::resting::account_rest_id(&provider_cfg.id, &account.id))
            .collect();
        let rotated: Vec<usize> = (0..accounts.len())
            .map(|offset| (start + offset) % accounts.len())
            .collect();
        let available: Vec<usize> = rotated
            .iter()
            .copied()
            .filter(|&index| !state.credential_is_resting(&rest_ids[index]))
            .collect();
        let base_order = if available.is_empty() {
            rotated
        } else {
            available
        };
        let quotas: Vec<Option<&agentx_auth::AccountQuota>> = accounts
            .iter()
            .map(|account| account.quota.as_ref())
            .collect();
        let account_order = crate::quota_order::order_account_indices(
            &base_order,
            preferred_index,
            &quotas,
            crate::now_ms(),
        );
        'accounts: for (pos, account_index) in account_order.iter().copied().enumerate() {
            let account = accounts[account_index];
            let rest_id = &rest_ids[account_index];
            let has_more = pos + 1 < account_order.len();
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
                    if has_more {
                        continue 'accounts;
                    }
                    break 'accounts;
                }
            };
            let mut refreshed_once = false;
            'account_attempt: loop {
                let mut headers = subscription::subscription_request_headers(
                    kind,
                    &token,
                    &target.provider.headers,
                );
                apply_client_identity(
                    &mut headers,
                    &target.provider.headers,
                    target.client_identity,
                    caller_user_agent.as_deref(),
                );
                let mut optional_retries = 0usize;
                let (response, started, diagnostics) = 'send: loop {
                    let attempt_diagnostics = crate::diagnostics::build_request_diagnostics(
                        &inbound_headers,
                        &url,
                        &headers,
                        &upstream_body,
                        req.stream,
                    );
                    let attempt_started = Instant::now();
                    match send_upstream(
                        &state.inner.http,
                        &url,
                        &headers,
                        &upstream_body,
                        req.stream,
                        request_timeout,
                    )
                    .await
                    {
                        Ok(response) => break (response, attempt_started, attempt_diagnostics),
                        Err(failure) => {
                            if optional_retries < 8
                                && crate::optional_fields::drop_refused_optional_fields(
                                    &state,
                                    &provider_cfg.id,
                                    target.protocol,
                                    &mut upstream_body,
                                    &failure,
                                )
                            {
                                optional_retries += 1;
                                continue 'send;
                            }
                            record_failure(
                                RecordContext {
                                    state: &state,
                                    target,
                                    inbound_protocol: inbound,
                                    requested_model: &requested_model,
                                    agent: agent.as_deref(),
                                    account: Some(account_label.as_str()),
                                    reasoning_effort: reasoning_effort.as_deref(),
                                    security: security_record.clone(),
                                },
                                attempt_started,
                                req.stream,
                                &failure,
                                attempt_diagnostics,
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
                                        continue 'account_attempt;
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
                                if let Some(duration) = crate::resting::rest_duration(&failure) {
                                    state.rest_credential(rest_id.clone(), duration);
                                }
                                if let Some(key) = &affinity_key {
                                    state.forget_affinity(key);
                                }
                                last_failure = Some(failure);
                                if has_more {
                                    continue 'accounts;
                                }
                                break 'accounts;
                            }
                            if crate::model_status::detect_model_deprecation(&failure).is_some() {
                                if let Some(key) = &affinity_key {
                                    state.forget_affinity(key);
                                }
                                return Err(failure);
                            }
                            if !failure.is_retriable() {
                                return Ok(failure_to_response(inbound, failure));
                            }
                            if let Some(key) = &affinity_key {
                                state.forget_affinity(key);
                            }
                            last_failure = Some(failure);
                            break 'accounts;
                        }
                    }
                };

                match finalize_success(
                    SuccessContext {
                        state: &state,
                        inbound,
                        target,
                        requested_model: &requested_model,
                        req: &req,
                        is_passthrough,
                        gemini_sse,
                        request_timeout,
                        started,
                        agent: agent.clone(),
                        account: Some(account_label.clone()),
                        security: security_record.clone(),
                        diagnostics: diagnostics.clone(),
                    },
                    response,
                )
                .await
                {
                    Ok(response) => {
                        state.clear_credential_rest(rest_id);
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
                        return Ok(response);
                    }
                    Err(failure) => {
                        record_failure(
                            RecordContext {
                                state: &state,
                                target,
                                inbound_protocol: inbound,
                                requested_model: &requested_model,
                                agent: agent.as_deref(),
                                account: Some(account_label.as_str()),
                                reasoning_effort: reasoning_effort.as_deref(),
                                security: security_record.clone(),
                            },
                            started,
                            req.stream,
                            &failure,
                            diagnostics,
                        )
                        .await;
                        let status = failure.raw_status();
                        subscription::record_upstream_failure(
                            &state,
                            &provider_cfg.id,
                            &account.id,
                            (status != 0).then_some(status),
                            &failure.summary(),
                        )
                        .await;
                        if let Some(key) = &affinity_key {
                            state.forget_affinity(key);
                        }
                        if crate::model_status::detect_model_deprecation(&failure).is_some() {
                            return Err(failure);
                        }
                        if should_try_next_key(&failure) {
                            if let Some(duration) = crate::resting::rest_duration(&failure) {
                                state.rest_credential(rest_id.clone(), duration);
                            }
                            last_failure = Some(failure);
                            if has_more {
                                continue 'accounts;
                            }
                            break 'accounts;
                        }
                        if !failure.is_retriable() {
                            return Ok(failure_to_response(inbound, failure));
                        }
                        last_failure = Some(failure);
                        break 'accounts;
                    }
                }
            }
        }
        return match last_failure {
            Some(failure) if should_try_next_key(&failure) => Err(failure),
            Some(failure) => Ok(failure_to_response(inbound, failure)),
            None => Err(service_unavailable("subscription request failed")),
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
    let rest_ids: Vec<String> = keys
        .iter()
        .map(|key| crate::resting::key_rest_id(&target.provider.id, key))
        .collect();
    let rotated: Vec<usize> = (0..keys.len())
        .map(|offset| (start + offset) % keys.len())
        .collect();
    let available: Vec<usize> = rotated
        .iter()
        .copied()
        .filter(|&index| !state.credential_is_resting(&rest_ids[index]))
        .collect();
    let key_order = if available.is_empty() {
        rotated
    } else {
        available
    };

    'keys: for (pos, key_index) in key_order.iter().copied().enumerate() {
        let key = keys[key_index];
        let rest_id = &rest_ids[key_index];
        let has_more = pos + 1 < key_order.len();
        let account_label = api_key_account_label(&state, &target.provider.id, key, key_index + 1);
        let mut headers = wire_protocol.auth_headers_with(key, &target.provider.headers);
        apply_client_identity(
            &mut headers,
            &target.provider.headers,
            target.client_identity,
            caller_user_agent.as_deref(),
        );
        let mut optional_retries = 0usize;
        let (response, started, diagnostics) = 'send: loop {
            let attempt_diagnostics = crate::diagnostics::build_request_diagnostics(
                &inbound_headers,
                &url,
                &headers,
                &upstream_body,
                req.stream,
            );
            let attempt_started = Instant::now();
            match send_upstream(
                &state.inner.http,
                &url,
                &headers,
                &upstream_body,
                req.stream,
                request_timeout,
            )
            .await
            {
                Ok(response) => break (response, attempt_started, attempt_diagnostics),
                Err(failure) => {
                    if optional_retries < 8
                        && crate::optional_fields::drop_refused_optional_fields(
                            &state,
                            &provider_cfg.id,
                            target.protocol,
                            &mut upstream_body,
                            &failure,
                        )
                    {
                        optional_retries += 1;
                        continue 'send;
                    }
                    record_failure(
                        RecordContext {
                            state: &state,
                            target,
                            inbound_protocol: inbound,
                            requested_model: &requested_model,
                            agent: agent.as_deref(),
                            account: account_label.as_deref(),
                            reasoning_effort: reasoning_effort.as_deref(),
                            security: security_record.clone(),
                        },
                        attempt_started,
                        req.stream,
                        &failure,
                        attempt_diagnostics,
                    )
                    .await;
                    if crate::model_status::detect_model_deprecation(&failure).is_some() {
                        if let Some(key) = &affinity_key {
                            state.forget_affinity(key);
                        }
                        return Err(failure);
                    }
                    if should_try_next_key(&failure) {
                        if let Some(duration) = crate::resting::rest_duration(&failure) {
                            state.rest_credential(rest_id.clone(), duration);
                        }
                        if let Some(key) = &affinity_key {
                            state.forget_affinity(key);
                        }
                        last_failure = Some(failure);
                        if has_more {
                            continue 'keys;
                        }
                        break 'keys;
                    }
                    if !failure.is_retriable() {
                        return Ok(failure_to_response(inbound, failure));
                    }
                    if let Some(key) = &affinity_key {
                        state.forget_affinity(key);
                    }
                    last_failure = Some(failure);
                    break 'keys;
                }
            }
        };

        match finalize_success(
            SuccessContext {
                state: &state,
                inbound,
                target,
                requested_model: &requested_model,
                req: &req,
                is_passthrough,
                gemini_sse,
                request_timeout,
                started,
                agent: agent.clone(),
                account: account_label.clone(),
                security: security_record.clone(),
                diagnostics: diagnostics.clone(),
            },
            response,
        )
        .await
        {
            Ok(response) => {
                state.clear_credential_rest(rest_id);
                if let Some(affinity_key) = &affinity_key {
                    state.remember_affinity(
                        affinity_key.clone(),
                        AffinityTarget::ApiKey {
                            fingerprint: affinity::key_fingerprint(key),
                        },
                    );
                }
                return Ok(response);
            }
            Err(failure) => {
                record_failure(
                    RecordContext {
                        state: &state,
                        target,
                        inbound_protocol: inbound,
                        requested_model: &requested_model,
                        agent: agent.as_deref(),
                        account: account_label.as_deref(),
                        reasoning_effort: reasoning_effort.as_deref(),
                        security: security_record.clone(),
                    },
                    started,
                    req.stream,
                    &failure,
                    diagnostics,
                )
                .await;
                if let Some(key) = &affinity_key {
                    state.forget_affinity(key);
                }
                if crate::model_status::detect_model_deprecation(&failure).is_some() {
                    return Err(failure);
                }
                if should_try_next_key(&failure) {
                    if let Some(duration) = crate::resting::rest_duration(&failure) {
                        state.rest_credential(rest_id.clone(), duration);
                    }
                    last_failure = Some(failure);
                    if has_more {
                        continue 'keys;
                    }
                    break 'keys;
                }
                if !failure.is_retriable() {
                    return Ok(failure_to_response(inbound, failure));
                }
                last_failure = Some(failure);
                break 'keys;
            }
        }
    }

    match last_failure {
        Some(failure) if should_try_next_key(&failure) => Err(failure),
        Some(failure) => Ok(failure_to_response(inbound, failure)),
        None => Err(service_unavailable("upstream request failed")),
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
    diagnostics: agentx_usage::RequestDiagnostics,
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
        diagnostics,
    } = ctx;
    let response_status = response.status().as_u16();
    let response_headers = crate::diagnostics::header_entries(response.headers());
    let mut diagnostics = diagnostics;
    diagnostics.response_status = response_status;
    diagnostics.response_headers = response_headers;
    let reasoning_effort = req
        .reasoning
        .as_ref()
        .and_then(|reasoning| reasoning.effective_effort());
    if req.stream {
        let gemini_json_array = inbound == Protocol::Gemini && !gemini_sse;
        let response = if is_passthrough {
            stream_same_protocol_passthrough(
                response,
                PassthroughParams {
                    protocol: target.protocol,
                    gemini_json_array,
                    usage_store: state.inner.usage_store.clone(),
                    ctx: StreamContext {
                        target: target.clone(),
                        requested_model: requested_model.to_string(),
                        request_timeout,
                        started,
                        agent: agent.clone(),
                        account: account.clone(),
                        reasoning_effort: reasoning_effort.clone(),
                        security: security.clone(),
                        security_engine: state.inner.security.clone(),
                        diagnostics,
                    },
                },
            )
        } else {
            stream_translated(
                response,
                StreamTranslateParams {
                    upstream_protocol: target.protocol,
                    inbound_protocol: inbound,
                    gemini_json_array,
                    usage_store: state.inner.usage_store.clone(),
                    ctx: StreamContext {
                        target: target.clone(),
                        requested_model: requested_model.to_string(),
                        request_timeout,
                        started,
                        agent: agent.clone(),
                        account: account.clone(),
                        reasoning_effort: reasoning_effort.clone(),
                        security: security.clone(),
                        security_engine: state.inner.security.clone(),
                        diagnostics,
                    },
                },
            )
        };
        return Ok(response);
    }

    let bytes = read_non_stream_body(response, request_timeout).await?;
    // Diagnostics are persisted to disk: capture the upstream (masked) body
    // before restoring placeholders so original secrets never land in details.
    let (response_preview, response_truncated) = crate::diagnostics::bytes_preview(&bytes);
    diagnostics.response_body = response_preview;
    diagnostics.response_body_truncated = response_truncated;
    let bytes = state.inner.security.restore_json_bytes(&bytes);
    if is_passthrough {
        let (rewritten, usage) =
            rewrite_same_protocol_response(&bytes, target.protocol, requested_model).map_err(
                |message| UpstreamFailure::Transport {
                    message,
                    timeout: false,
                },
            )?;
        record_success(
            RecordContext {
                state,
                target,
                inbound_protocol: inbound,
                requested_model,
                agent: agent.as_deref(),
                account: account.as_deref(),
                reasoning_effort: reasoning_effort.as_deref(),
                security,
            },
            started,
            usage,
            diagnostics,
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
        .and_then(|v| decode_response(target.protocol, &v).map_err(|e| e.to_string()));
    match decoded {
        Ok(ir_resp) => {
            let usage = ir_resp.usage;
            record_success(
                RecordContext {
                    state,
                    target,
                    inbound_protocol: inbound,
                    requested_model,
                    agent: agent.as_deref(),
                    account: account.as_deref(),
                    reasoning_effort: reasoning_effort.as_deref(),
                    security,
                },
                started,
                usage,
                diagnostics,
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
        headers: Vec::new(),
        forward_headers: Vec::new(),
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
        UpstreamFailure::Http {
            status,
            body,
            forward_headers,
            ..
        } => {
            let msg = extract_upstream_error_message(&body);
            let mut response = proxy_error_response(inbound, status, &msg);
            for entry in forward_headers {
                if let (Ok(name), Ok(value)) = (
                    axum::http::HeaderName::from_bytes(entry.name.as_bytes()),
                    axum::http::HeaderValue::from_str(&entry.value),
                ) {
                    response.headers_mut().insert(name, value);
                }
            }
            response
        }
    }
}

fn append_query_param(url: &str, key: &str, value: &str) -> String {
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}{key}={value}")
}

fn supports_openai_prompt_cache_key(protocol: Protocol, base_url: &str) -> bool {
    match protocol {
        Protocol::Responses => true,
        Protocol::OpenAi => {
            let authority = base_url
                .split_once("://")
                .map(|(_, rest)| rest)
                .unwrap_or(base_url)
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
