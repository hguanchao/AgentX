//! Usage-row recording and attribution helpers for proxied requests.

use std::time::Instant;

use agentx_core::routing::ProviderTarget;
use agentx_core::Protocol;
use agentx_usage::{RequestDiagnostics, SecurityRecord, UsageRecord};
use axum::http::{header, HeaderMap, StatusCode};

use crate::diagnostics::new_request_id;
use crate::upstream::UpstreamFailure;
use crate::{now_ms, AppState};
/// Attribution fields shared by every usage row written from the proxy.
pub(super) struct RecordContext<'a> {
    pub(super) state: &'a AppState,
    pub(super) target: &'a ProviderTarget,
    pub(super) inbound_protocol: Protocol,
    pub(super) requested_model: &'a str,
    pub(super) agent: Option<&'a str>,
    pub(super) account: Option<&'a str>,
    pub(super) reasoning_effort: Option<&'a str>,
    pub(super) security: Option<SecurityRecord>,
}

pub(super) async fn record_blocked(
    ctx: RecordContext<'_>,
    stream: bool,
    message: &str,
    security: &SecurityRecord,
    mut diagnostics: RequestDiagnostics,
) {
    let RecordContext {
        state,
        target,
        inbound_protocol,
        requested_model,
        agent,
        reasoning_effort,
        ..
    } = ctx;
    diagnostics.response_status = StatusCode::FORBIDDEN.as_u16();
    diagnostics.response_body = message.to_string();
    // The blocked body can still contain the raw value that triggered the
    // security guard (actions are applied after inspection). Never persist it.
    diagnostics.request_body =
        "请求体包含触发安全防护的敏感内容，已拦截且未保留".to_string();
    diagnostics.request_body_truncated = false;
    let request_id = new_request_id();
    let record = UsageRecord {
        timestamp_ms: now_ms(),
        kind: "chat".into(),
        inbound_protocol: Some(inbound_protocol.as_str().to_string()),
        upstream_protocol: Some(target.protocol.as_str().to_string()),
        request_id: Some(request_id.clone()),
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
        reasoning_effort: reasoning_effort.map(str::to_string),
        first_token_ms: None,
        security: Some(security.clone()),
    };
    let (detail_result, append_result) = tokio::join!(
        state
            .inner
            .usage_store
            .save_detail(&request_id, &diagnostics),
        state.inner.usage_store.append(&record)
    );
    if let Err(err) = detail_result {
        tracing::warn!(%err, "failed to persist blocked request diagnostics");
    }
    if let Err(err) = append_result {
        tracing::warn!(%err, "failed to persist blocked usage record");
    }
}

pub(super) async fn record_success(
    ctx: RecordContext<'_>,
    started: Instant,
    usage: agentx_core::ir::Usage,
    diagnostics: RequestDiagnostics,
) {
    let RecordContext {
        state,
        target,
        inbound_protocol,
        requested_model,
        agent,
        account,
        reasoning_effort,
        security,
    } = ctx;
    let request_id = new_request_id();
    let record = UsageRecord {
        timestamp_ms: now_ms(),
        kind: "chat".into(),
        inbound_protocol: Some(inbound_protocol.as_str().to_string()),
        upstream_protocol: Some(target.protocol.as_str().to_string()),
        request_id: Some(request_id.clone()),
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
        reasoning_effort: reasoning_effort.map(str::to_string),
        first_token_ms: None,
        security,
    };
    let (detail_result, append_result) = tokio::join!(
        state
            .inner
            .usage_store
            .save_detail(&request_id, &diagnostics),
        state.inner.usage_store.append(&record)
    );
    if let Err(err) = detail_result {
        tracing::warn!(%err, "failed to persist request diagnostics");
    }
    if let Err(err) = append_result {
        tracing::warn!(%err, "failed to persist usage record");
    }
}

pub(super) async fn record_failure(
    ctx: RecordContext<'_>,
    started: Instant,
    stream: bool,
    failure: &UpstreamFailure,
    mut diagnostics: RequestDiagnostics,
) {
    let RecordContext {
        state,
        target,
        inbound_protocol,
        requested_model,
        agent,
        account,
        reasoning_effort,
        security,
    } = ctx;
    if let Some(reason) = crate::model_status::detect_model_deprecation(failure) {
        let status = failure.raw_status();
        let newly = state.mark_model_delisted(
            &target.provider.id,
            &target.provider.name,
            &target.upstream_model,
            &reason,
            (status != 0).then_some(status),
        );
        if newly {
            tracing::warn!(
                provider = %target.provider.id,
                model = %target.upstream_model,
                "上游提示模型不存在或已废弃，已临时下架该模型"
            );
        }
    }
    crate::diagnostics::apply_failure_diagnostics(&mut diagnostics, failure);
    tracing::warn!(provider = %target.provider.id, error = %failure.summary(), "upstream attempt failed");
    let request_id = new_request_id();
    let record = UsageRecord {
        timestamp_ms: now_ms(),
        kind: "chat".into(),
        inbound_protocol: Some(inbound_protocol.as_str().to_string()),
        upstream_protocol: Some(target.protocol.as_str().to_string()),
        request_id: Some(request_id.clone()),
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
        reasoning_effort: reasoning_effort.map(str::to_string),
        first_token_ms: None,
        security,
    };
    let (detail_result, append_result) = tokio::join!(
        state
            .inner
            .usage_store
            .save_detail(&request_id, &diagnostics),
        state.inner.usage_store.append(&record)
    );
    if let Err(err) = detail_result {
        tracing::warn!(%err, "failed to persist failed request diagnostics");
    }
    if let Err(err) = append_result {
        tracing::warn!(%err, "failed to persist failure usage record");
    }
}

/// 从请求头识别调用方 Agent，写入请求记录供用量页展示。
pub(super) fn detect_agent(headers: &HeaderMap) -> Option<String> {
    if let Some(agent) = headers
        .get("x-agentx-agent")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        if let Some(decoded) = decode_agent_label(agent) {
            return Some(decoded);
        }
        return Some(agent.to_string());
    }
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

/// 还原认证中间件为非 ASCII 密钥名称写入的 `axkey:<hex>` 归因头。
fn decode_agent_label(raw: &str) -> Option<String> {
    let hex = raw.strip_prefix("axkey:")?;
    if hex.is_empty() || hex.len() % 2 != 0 {
        return None;
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    for index in (0..hex.len()).step_by(2) {
        let pair = hex.get(index..index + 2)?;
        bytes.push(u8::from_str_radix(pair, 16).ok()?);
    }
    String::from_utf8(bytes).ok()
}

pub(super) fn subscription_account_label(account: &agentx_config::AccountConfig) -> String {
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

pub(super) fn api_key_account_label(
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn detect_agent_prefers_authenticated_caller_header() {
        let mut headers = HeaderMap::new();
        headers.insert("x-agentx-agent", HeaderValue::from_static("Qoder"));
        headers.insert(
            header::USER_AGENT,
            HeaderValue::from_static("codex-cli/1.0"),
        );
        assert_eq!(detect_agent(&headers).as_deref(), Some("Qoder"));
    }

    #[test]
    fn detect_agent_falls_back_to_user_agent() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::USER_AGENT,
            HeaderValue::from_static("claude-cli/2.1.0 (external, cli)"),
        );
        assert_eq!(detect_agent(&headers).as_deref(), Some("Claude Code"));
    }
}
