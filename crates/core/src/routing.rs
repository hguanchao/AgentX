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
    #[serde(default)]
    pub api_keys: Vec<String>,
    pub models: Vec<String>,
    #[serde(default)]
    pub model_map: HashMap<String, String>,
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

/// Selects the single enabled provider that serves `requested_model`.
///
/// Priority:
/// 1. First enabled provider listing `requested_model` in `models` (exact name,
///    including plugin virtual models already named `provider/model`).
/// 2. First enabled provider mapping `requested_model` in `model_map`.
/// 3. Qualified reference `providerId/modelId` pointing at an enabled provider's id;
///    the part after the first `/` is used as the model (and resolved through that
///    provider's `model_map`).
/// 4. First enabled provider (model passthrough for uncatalogued names).
pub fn select_provider(
    providers: &[ProviderEndpoint],
    requested_model: &str,
) -> Result<ProviderTarget, RouteError> {
    let enabled: Vec<&ProviderEndpoint> = providers.iter().filter(|p| p.enabled).collect();
    // 1. 精确模型名（插件虚拟模型本身已带 `供应商ID/` 前缀）
    if let Some(primary) = enabled
        .iter()
        .copied()
        .find(|p| p.models.iter().any(|m| m == requested_model))
    {
        return Ok(ProviderTarget {
            upstream_model: primary.map_model(requested_model),
            provider: primary.clone(),
        });
    }
    // 2. 精确别名
    if let Some(primary) = enabled
        .iter()
        .copied()
        .find(|p| p.model_map.contains_key(requested_model))
    {
        return Ok(ProviderTarget {
            upstream_model: primary.map_model(requested_model),
            provider: primary.clone(),
        });
    }
    // 3. 供应商限定名 `供应商ID/模型ID`
    if let Some((provider_id, model)) = requested_model.split_once('/') {
        if let Some(primary) = enabled.iter().copied().find(|p| p.id == provider_id) {
            return Ok(ProviderTarget {
                upstream_model: primary.map_model(model),
                provider: primary.clone(),
            });
        }
    }
    // 4. 未命中的名称透传给第一个启用的供应商
    let primary = enabled
        .first()
        .copied()
        .ok_or(RouteError::NoEnabledProvider)?;
    Ok(ProviderTarget {
        upstream_model: primary.map_model(requested_model),
        provider: primary.clone(),
    })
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
            api_keys: vec![String::new()],
            models: models.iter().map(|s| s.to_string()).collect(),
            model_map: HashMap::new(),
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

    #[test]
    fn no_enabled_providers_is_an_error() {
        let list = vec![provider("a", &[], false)];
        assert_eq!(
            select_provider(&list, "m"),
            Err(RouteError::NoEnabledProvider)
        );
    }
}
