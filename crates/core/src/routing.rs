use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::client_identity::ClientIdentity;
use crate::protocol::Protocol;

/// Lightweight view of a configured provider used by routing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderEndpoint {
    pub id: String,
    pub name: String,
    pub protocol: Protocol,
    pub base_url: String,
    /// Per-protocol Base URLs, keyed by protocol name.
    #[serde(default)]
    pub base_urls: HashMap<String, String>,
    #[serde(default)]
    pub api_keys: Vec<String>,
    pub models: Vec<String>,
    #[serde(default)]
    pub model_map: HashMap<String, String>,
    /// Pinned upstream protocol per model id or alias; absent means auto.
    #[serde(default)]
    pub model_protocols: HashMap<String, Protocol>,
    /// Per-model client identity overrides; absent falls back to the provider's.
    #[serde(default)]
    pub model_client_identities: HashMap<String, ClientIdentity>,
    pub enabled: bool,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub extra_body: HashMap<String, Value>,
    /// 发往上游时使用的客户端标识策略。
    #[serde(default)]
    pub client_identity: ClientIdentity,
}

/// A resolved provider with the upstream model name to request.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderTarget {
    pub provider: ProviderEndpoint,
    pub upstream_model: String,
    /// Effective upstream protocol (pinned per model or auto selected).
    pub protocol: Protocol,
    /// Effective Base URL paired with `protocol`.
    pub base_url: String,
    /// Effective client identity: the model's override, else the provider's.
    pub client_identity: ClientIdentity,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RouteError {
    #[error("no enabled provider is configured")]
    NoEnabledProvider,
}

impl ProviderEndpoint {
    /// Maps the caller's model name to this provider's upstream model name.
    pub fn map_model(&self, requested: &str) -> String {
        self.model_map
            .get(requested)
            .cloned()
            .unwrap_or_else(|| requested.to_string())
    }
}

/// Selects all enabled providers that can serve `requested_model`, in config
/// order, so the gateway can fall back to the next provider when the first
/// fails with a retriable error.
///
/// Priority:
/// 1. Every enabled provider listing `requested_model` in `models`.
/// 2. Every enabled provider mapping `requested_model` in `model_map`.
/// 3. Qualified reference `providerId/modelId` (pinned to that provider only).
/// 4. First enabled provider (model passthrough for uncatalogued names).
pub fn select_provider_candidates(
    providers: &[ProviderEndpoint],
    requested_model: &str,
) -> Result<Vec<ProviderTarget>, RouteError> {
    let enabled: Vec<&ProviderEndpoint> = providers.iter().filter(|p| p.enabled).collect();
    if enabled.is_empty() {
        return Err(RouteError::NoEnabledProvider);
    }
    // 1. 精确模型名（插件虚拟模型本身已带 `供应商ID/` 前缀）
    let exact: Vec<ProviderTarget> = enabled
        .iter()
        .copied()
        .filter(|p| p.models.iter().any(|m| m == requested_model))
        .map(|p| target_for(p, requested_model, p.map_model(requested_model)))
        .collect();
    if !exact.is_empty() {
        return Ok(exact);
    }
    // 2. 精确别名
    let aliases: Vec<ProviderTarget> = enabled
        .iter()
        .copied()
        .filter(|p| p.model_map.contains_key(requested_model))
        .map(|p| target_for(p, requested_model, p.map_model(requested_model)))
        .collect();
    if !aliases.is_empty() {
        return Ok(aliases);
    }
    // 3. 供应商限定名 `供应商ID/模型ID`（显式限定到该供应商，不做跨供应商 fallback）
    if let Some((provider_id, model)) = requested_model.split_once('/') {
        if let Some(primary) = enabled.iter().copied().find(|p| p.id == provider_id) {
            return Ok(vec![target_for(
                primary,
                requested_model,
                primary.map_model(model),
            )]);
        }
    }
    // 4. 未命中的名称透传给第一个启用的供应商
    let primary = enabled[0];
    Ok(vec![target_for(
        primary,
        requested_model,
        primary.map_model(requested_model),
    )])
}

/// Selects the first enabled provider that serves `requested_model`.
/// Kept for callers that only need the primary target; proxy routing uses
/// [`select_provider_candidates`] to enable provider-level fallback.
pub fn select_provider(
    providers: &[ProviderEndpoint],
    requested_model: &str,
) -> Result<ProviderTarget, RouteError> {
    select_provider_candidates(providers, requested_model).map(|mut targets| targets.remove(0))
}

/// Resolves a routing group's ordered candidates into upstream targets.
///
/// Each candidate must be a qualified `providerId/modelId` (the model part may
/// itself contain `/` or be a provider alias). Candidates whose provider is
/// missing or disabled, or whose shape is invalid, are skipped; duplicates are
/// ignored while keeping the first occurrence.
pub fn select_group_candidates(
    providers: &[ProviderEndpoint],
    candidates: &[String],
) -> Vec<ProviderTarget> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in candidates {
        let candidate = raw.trim();
        let Some((provider_id, model)) = candidate.split_once('/') else {
            continue;
        };
        if provider_id.is_empty() || model.is_empty() {
            continue;
        }
        let Some(provider) = providers
            .iter()
            .find(|provider| provider.enabled && provider.id == provider_id)
        else {
            continue;
        };
        if !seen.insert((provider_id, model)) {
            continue;
        }
        out.push(target_for(
            provider,
            candidate,
            provider.map_model(model),
        ));
    }
    out
}

fn target_for(
    provider: &ProviderEndpoint,
    requested_model: &str,
    upstream_model: String,
) -> ProviderTarget {
    let (protocol, base_url) = resolve_transport(provider, requested_model, &upstream_model);
    let client_identity =
        resolve_client_identity(provider, requested_model, &upstream_model);
    ProviderTarget {
        provider: provider.clone(),
        upstream_model,
        protocol,
        base_url,
        client_identity,
    }
}

/// Resolves the client identity for a request: a model-level override wins over
/// the provider-level setting for the same lookup keys used by protocol pinning.
fn resolve_client_identity(
    provider: &ProviderEndpoint,
    requested_model: &str,
    upstream_model: &str,
) -> ClientIdentity {
    let prefix = format!("{}/", provider.id);
    let lookup_key = requested_model
        .strip_prefix(&prefix)
        .unwrap_or(requested_model)
        .trim();
    provider
        .model_client_identities
        .get(lookup_key)
        .or_else(|| provider.model_client_identities.get(upstream_model))
        .or_else(|| provider.model_client_identities.get(requested_model))
        .copied()
        .unwrap_or(provider.client_identity)
}

/// Resolves which upstream protocol and Base URL a request uses.
///
/// Order:
/// 1. Protocol pinned in the model's settings when a Base URL for it exists.
/// 2. Claude models prefer Anthropic Messages when an Anthropic Base URL is configured.
/// 3. OpenAI models prefer Responses on OpenAI/PipeLLM/Azure Responses addresses.
/// 4. The provider's active protocol, else the first configured protocol URL.
fn resolve_transport(
    provider: &ProviderEndpoint,
    requested_model: &str,
    upstream_model: &str,
) -> (Protocol, String) {
    let prefix = format!("{}/", provider.id);
    let lookup_key = requested_model
        .strip_prefix(&prefix)
        .unwrap_or(requested_model)
        .trim();
    let pinned = provider
        .model_protocols
        .get(lookup_key)
        .or_else(|| provider.model_protocols.get(upstream_model))
        .or_else(|| provider.model_protocols.get(requested_model))
        .copied();
    let url_for = |protocol: Protocol| -> Option<String> {
        provider
            .base_urls
            .get(protocol.as_str())
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    if let Some(protocol) = pinned {
        if let Some(base_url) = url_for(protocol) {
            return (protocol, base_url);
        }
    }
    let short_model = lookup_key.rsplit('/').next().unwrap_or(lookup_key);
    if is_claude_model(short_model) {
        if let Some(base_url) = url_for(Protocol::Anthropic) {
            return (Protocol::Anthropic, base_url);
        }
    }
    if is_openai_model(short_model) {
        if let Some(base_url) = url_for(Protocol::Responses) {
            if is_openai_responses_host(&base_url) {
                return (Protocol::Responses, base_url);
            }
        }
    }
    if let Some(base_url) = url_for(provider.protocol) {
        return (provider.protocol, base_url);
    }
    for protocol in [
        Protocol::OpenAi,
        Protocol::Responses,
        Protocol::Anthropic,
        Protocol::Gemini,
    ] {
        if let Some(base_url) = url_for(protocol) {
            return (protocol, base_url);
        }
    }
    (provider.protocol, provider.base_url.clone())
}

fn is_claude_model(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("claude")
}

fn is_openai_model(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("gpt-")
        || lower.starts_with("codex")
        || (lower.len() > 1 && lower.as_bytes()[0] == b'o' && lower.as_bytes()[1].is_ascii_digit())
}

fn is_openai_responses_host(base_url: &str) -> bool {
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
    host == "api.openai.com" || host == "api.pipellm.ai" || host.ends_with(".openai.azure.com")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(id: &str, models: &[&str], enabled: bool) -> ProviderEndpoint {
        ProviderEndpoint {
            id: id.to_string(),
            name: id.to_string(),
            protocol: Protocol::OpenAi,
            base_url: format!("http://{id}.local/v1"),
            base_urls: HashMap::new(),
            api_keys: vec![String::new()],
            models: models.iter().map(|s| s.to_string()).collect(),
            model_map: HashMap::new(),
            model_protocols: HashMap::new(),
            model_client_identities: HashMap::new(),
            enabled,
            headers: HashMap::new(),
            extra_body: HashMap::new(),
            client_identity: ClientIdentity::Passthrough,
        }
    }

    #[test]
    fn prefers_explicit_model_list_then_alias_then_first_enabled() {
        let mut p1 = provider("a", &["m1"], true);
        p1.model_map.insert("alias".into(), "m1-upstream".into());
        let p2 = provider("b", &["m2"], true);
        let list = vec![p1, p2];

        let target = select_provider(&list, "m2").unwrap();
        assert_eq!(target.provider.id, "b");

        let target = select_provider(&list, "alias").unwrap();
        assert_eq!(target.provider.id, "a");
        assert_eq!(target.upstream_model, "m1-upstream");

        let target = select_provider(&list, "unknown").unwrap();
        assert_eq!(target.provider.id, "a");
        assert_eq!(target.upstream_model, "unknown");
    }

    #[test]
    fn candidates_include_all_matching_providers_in_config_order() {
        let p1 = provider("a", &["m"], true);
        let p2 = provider("b", &["m", "other"], true);
        let mut p3 = provider("c", &["c-only"], true);
        p3.model_map.insert("alias".into(), "up-c".into());
        let p4 = provider("d", &[], true);
        let list = vec![p1, p2, p3, p4];

        let ids = |model: &str| -> Vec<String> {
            select_provider_candidates(&list, model)
                .unwrap()
                .into_iter()
                .map(|target| target.provider.id)
                .collect()
        };
        assert_eq!(ids("m"), vec!["a", "b"]);
        assert_eq!(ids("alias"), vec!["c"]);
        // Qualified references stay pinned to the named provider.
        assert_eq!(ids("b/m"), vec!["b"]);
        // Uncatalogued names keep the historical first-enabled passthrough.
        assert_eq!(ids("uncatalogued"), vec!["a"]);
    }

    #[test]
    fn disabled_providers_are_skipped() {
        let p1 = provider("a", &["m"], false);
        let p2 = provider("b", &["m"], true);
        let target = select_provider(&[p1, p2], "m").unwrap();
        assert_eq!(target.provider.id, "b");
    }

    #[test]
    fn qualified_reference_routes_to_named_provider() {
        let mut p1 = provider("a", &["shared"], true);
        p1.model_map.insert("alias".into(), "upstream".into());
        let p2 = provider("b", &["shared", "only-b"], true);
        let list = vec![p1, p2];

        // 同名模型按供应商前缀分流
        let target = select_provider(&list, "b/shared").unwrap();
        assert_eq!(target.provider.id, "b");
        assert_eq!(target.upstream_model, "shared");

        // 限定名内的别名按该供应商的 model_map 解析
        let target = select_provider(&list, "a/alias").unwrap();
        assert_eq!(target.provider.id, "a");
        assert_eq!(target.upstream_model, "upstream");

        // 未收录的模型仍可显式指定供应商透传
        let target = select_provider(&list, "b/arbitrary").unwrap();
        assert_eq!(target.provider.id, "b");
        assert_eq!(target.upstream_model, "arbitrary");

        // 模型自身带斜杠时只切第一个斜杠
        let target = select_provider(&list, "a/vendor/nested").unwrap();
        assert_eq!(target.provider.id, "a");
        assert_eq!(target.upstream_model, "vendor/nested");

        // 前缀对不上任何供应商时退回原有规则
        let target = select_provider(&list, "unknown/shared").unwrap();
        assert_eq!(target.provider.id, "a");
        assert_eq!(target.upstream_model, "unknown/shared");
    }

    fn provider_with_urls(id: &str, models: &[&str]) -> ProviderEndpoint {
        let mut p = provider(id, models, true);
        p.base_url = "https://relay.example/v1".into();
        p.base_urls
            .insert("openai".into(), "https://relay.example/v1".into());
        p.base_urls
            .insert("responses".into(), "https://relay.example/v1".into());
        p.base_urls
            .insert("anthropic".into(), "https://relay.example".into());
        p.base_urls
            .insert("gemini".into(), "https://relay.example/v1beta".into());
        p
    }

    #[test]
    fn auto_protocol_prefers_anthropic_for_claude_and_provider_default_otherwise() {
        let list = vec![provider_with_urls(
            "relay",
            &["claude-opus-5-5", "gpt-6.2-sol", "kimi-k3"],
        )];

        let claude = select_provider(&list, "relay/claude-opus-5-5").unwrap();
        assert_eq!(claude.protocol, Protocol::Anthropic);
        assert_eq!(claude.base_url, "https://relay.example");

        let gpt = select_provider(&list, "relay/gpt-6.2-sol").unwrap();
        assert_eq!(gpt.protocol, Protocol::OpenAi);
        assert_eq!(gpt.base_url, "https://relay.example/v1");

        let kimi = select_provider(&list, "relay/kimi-k3").unwrap();
        assert_eq!(kimi.protocol, Protocol::OpenAi);
        assert_eq!(kimi.base_url, "https://relay.example/v1");
    }

    #[test]
    fn auto_protocol_prefers_responses_for_openai_hosts() {
        let mut p = provider_with_urls("official", &["gpt-6.2-sol"]);
        p.protocol = Protocol::OpenAi;
        p.base_url = "https://api.openai.com/v1".into();
        p.base_urls
            .insert("openai".into(), "https://api.openai.com/v1".into());
        p.base_urls
            .insert("responses".into(), "https://api.openai.com/v1".into());
        let target = select_provider(&[p], "official/gpt-6.2-sol").unwrap();
        assert_eq!(target.protocol, Protocol::Responses);
        assert_eq!(target.base_url, "https://api.openai.com/v1");
    }

    #[test]
    fn model_client_identity_overrides_provider_identity() {
        let mut p = provider("relay", &["gpt-6.2-sol", "m2"], true);
        p.client_identity = ClientIdentity::Codex;
        p.model_client_identities
            .insert("gpt-6.2-sol".into(), ClientIdentity::ClaudeCode);
        p.model_map.insert("alias".into(), "gpt-6.2-sol".into());
        let list = vec![p];

        for model in ["relay/gpt-6.2-sol", "gpt-6.2-sol", "alias"] {
            let target = select_provider(&list, model).unwrap();
            assert_eq!(target.client_identity, ClientIdentity::ClaudeCode, "{model}");
        }
        for model in ["relay/m2", "m2", "unknown"] {
            let target = select_provider(&list, model).unwrap();
            assert_eq!(target.client_identity, ClientIdentity::Codex, "{model}");
        }
    }

    #[test]
    fn pinned_model_protocol_overrides_auto_selection() {
        let mut p = provider_with_urls("relay", &["claude-opus-5-5", "kimi-k3"]);
        p.model_protocols
            .insert("claude-opus-5-5".into(), Protocol::OpenAi);
        p.model_protocols.insert("kimi-k3".into(), Protocol::Gemini);
        let list = vec![p];

        let claude = select_provider(&list, "relay/claude-opus-5-5").unwrap();
        assert_eq!(claude.protocol, Protocol::OpenAi);
        assert_eq!(claude.base_url, "https://relay.example/v1");

        let kimi = select_provider(&list, "relay/kimi-k3").unwrap();
        assert_eq!(kimi.protocol, Protocol::Gemini);
        assert_eq!(kimi.base_url, "https://relay.example/v1beta");
    }

    #[test]
    fn group_candidates_follow_listed_order_and_skip_unavailable() {
        let a = provider_with_urls("a", &["m1"]);
        let mut b = provider("b", &["m2"], false);
        b.base_url = "http://b.local/v1".into();
        let c = provider_with_urls("c", &["vendor/m3"]);
        let mut a_with_alias = a.clone();
        a_with_alias
            .model_map
            .insert("fast".into(), "m1-upstream".into());
        let list = vec![a_with_alias, b, c];

        let candidates = vec![
            "c/vendor/m3".to_string(),
            "b/m2".to_string(),
            "missing/m".to_string(),
            "a/fast".to_string(),
            "c/vendor/m3".to_string(),
            "bad".to_string(),
            "a/".to_string(),
        ];
        let targets = select_group_candidates(&list, &candidates);
        let summary: Vec<(String, String)> = targets
            .iter()
            .map(|target| (target.provider.id.clone(), target.upstream_model.clone()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("c".to_string(), "vendor/m3".to_string()),
                ("a".to_string(), "m1-upstream".to_string()),
            ]
        );
        // 路由组内候选按自身协议解析，不互相影响。
        assert_eq!(targets[0].protocol, Protocol::OpenAi);
        assert!(targets[0].base_url.starts_with("https://relay.example"));
    }

    #[test]
    fn group_candidates_empty_when_nothing_usable() {
        let disabled = provider("a", &["m"], false);
        assert!(select_group_candidates(&[disabled], &["a/m".to_string()]).is_empty());
        assert!(select_group_candidates(&[], &[]).is_empty());
    }

    #[test]
    fn no_enabled_providers_is_an_error() {
        let list = vec![provider("a", &[], false)];
        assert_eq!(
            select_provider(&list, "m"),
            Err(RouteError::NoEnabledProvider)
        );
    }
}
