//! AgentX configuration model, validation and atomic persistence.
#![forbid(unsafe_code)]

mod capabilities;
mod model;
mod route_group;
mod store;

pub use capabilities::{
    CapabilitiesConfig, CapabilityTarget, NativeSearchMode, SearchApiConfig, SearchApiKind,
    SearchConfig, SearchPreference, SearchProviderChoice,
};
pub use model::{
    is_valid_provider_id, AccountConfig, AuthMode, GatewayConfig, GatewayKeyConfig, ModelSettings,
    ProviderConfig, PublicAccount, PublicProvider, MODEL_CAPABILITIES, MODEL_INPUT_TYPES,
    MODEL_REASONING_EFFORTS,
};
pub use route_group::{RouteGroupConfig, RouteGroupStrategy, ROUTE_GROUP_PREFIX};
pub use store::{
    default_config_path, default_data_dir, AppConfig, CloseBehavior, ConfigError, ConfigStore,
    PreferencesConfig, ProxyMode, ReduceMotionMode, SecurityAction, SecurityConfig, SecurityRule,
};

/// Generates a fresh gateway client API key.
pub fn generate_gateway_api_key() -> String {
    format!("sk-{}", uuid::Uuid::new_v4().simple())
}

/// Trims, drops empty entries and de-duplicates API keys while keeping order.
pub fn normalize_api_keys<I>(keys: I) -> Vec<String>
where
    I: IntoIterator<Item = String>,
{
    let mut out = Vec::new();
    for key in keys {
        let trimmed = key.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

/// Builds a short masked preview of an API key for display purposes.
pub(crate) fn mask_api_key(key: &str) -> Option<String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return None;
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 4 {
        return Some("****".to_string());
    }
    let prefix: String = chars.iter().take(3).collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    Some(format!("{prefix}...{suffix}"))
}
