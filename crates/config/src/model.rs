use std::collections::{HashMap, HashSet};

use agentx_auth::{AccountQuota, AccountStatus, SubscriptionKind};
use agentx_core::routing::ProviderEndpoint;
use agentx_core::{ClientIdentity, Protocol};
use serde::{Deserialize, Deserializer, Serialize};

use crate::{mask_api_key, normalize_api_keys};

const RESERVED_EXTRA_BODY_KEYS: &[&str] = &[
    "model",
    "messages",
    "input",
    "contents",
    "system",
    "systemInstruction",
    "system_instruction",
    "instructions",
    "tools",
    "stream",
    "stream_options",
];

#[derive(Deserialize)]
#[serde(untagged)]
enum ApiKeysRepr {
    One(String),
    Many(Vec<String>),
}

fn deserialize_api_keys<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let repr = Option::<ApiKeysRepr>::deserialize(deserializer)?;
    Ok(match repr {
        Some(ApiKeysRepr::One(key)) => normalize_api_keys([key]),
        Some(ApiKeysRepr::Many(keys)) => normalize_api_keys(keys),
        None => Vec::new(),
    })
}

/// How AgentX authenticates upstream requests for a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthMode {
    #[default]
    ApiKey,
    Subscription,
}

/// Persisted subscription account metadata (tokens live only in the encrypted vault).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountConfig {
    pub id: String,
    pub kind: SubscriptionKind,
    pub label: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub plan: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub status: AccountStatus,
    #[serde(default)]
    pub expires_at_ms: i64,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub quota: Option<AccountQuota>,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub updated_at_ms: i64,
}

impl AccountConfig {
    pub fn to_public(&self) -> PublicAccount {
        PublicAccount {
            id: self.id.clone(),
            kind: self.kind,
            label: self.label.clone(),
            email: self.email.clone(),
            plan: self.plan.clone(),
            enabled: self.enabled,
            status: self.status,
            expires_at_ms: self.expires_at_ms,
            last_error: self.last_error.clone(),
            quota: self.quota.clone(),
            created_at_ms: self.created_at_ms,
            updated_at_ms: self.updated_at_ms,
        }
    }
}

/// Account metadata exposed over the management API (never contains tokens).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicAccount {
    pub id: String,
    pub kind: SubscriptionKind,
    pub label: String,
    pub email: Option<String>,
    pub plan: Option<String>,
    pub enabled: bool,
    pub status: AccountStatus,
    pub expires_at_ms: i64,
    pub last_error: Option<String>,
    pub quota: Option<AccountQuota>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Per-model metadata configured in the provider editor.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSettings {
    /// Pinned upstream protocol for this model; `None` lets routing choose automatically.
    #[serde(default)]
    pub protocol: Option<Protocol>,
    #[serde(default)]
    pub context_window: Option<u64>,
    #[serde(default)]
    pub max_output: Option<u64>,
    #[serde(default)]
    pub price_input: Option<f64>,
    #[serde(default)]
    pub price_output: Option<f64>,
    #[serde(default)]
    pub input_types: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub reasoning_efforts: Vec<String>,
    /// 覆盖供应商级别的客户端标识；`None` 跟随供应商配置。
    #[serde(default)]
    pub client_identity: Option<ClientIdentity>,
}

pub const MODEL_INPUT_TYPES: &[&str] = &["text", "image", "audio", "video", "pdf"];
pub const MODEL_CAPABILITIES: &[&str] = &[
    "tools",
    "structured_output",
    "reasoning",
    "prompt_cache",
    "web_search",
    "image_generation",
    "video_generation",
    "speech_to_text",
    "text_to_speech",
];
pub const MODEL_REASONING_EFFORTS: &[&str] = &["off", "low", "medium", "high", "max"];

fn normalize_values(values: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for raw in values {
        let value = raw.trim().to_string();
        if !value.is_empty() && !out.contains(&value) {
            out.push(value);
        }
    }
    out
}

impl ModelSettings {
    pub fn normalized(mut self) -> Self {
        self.input_types = normalize_values(self.input_types);
        self.capabilities = normalize_values(self.capabilities);
        self.reasoning_efforts = normalize_values(self.reasoning_efforts);
        self
    }

    pub fn validate_for(&self, model_id: &str) -> Result<(), String> {
        if self.context_window == Some(0) {
            return Err(format!("模型「{model_id}」上下文窗口需为正整数"));
        }
        if self.max_output == Some(0) {
            return Err(format!("模型「{model_id}」最大输出需为正整数"));
        }
        for (label, value) in [
            ("输入价格", self.price_input),
            ("输出价格", self.price_output),
        ] {
            if let Some(price) = value {
                if !price.is_finite() || price < 0.0 {
                    return Err(format!("模型「{model_id}」{label}不能为负数"));
                }
            }
        }
        for value in &self.input_types {
            if !MODEL_INPUT_TYPES.contains(&value.as_str()) {
                return Err(format!("模型「{model_id}」包含不支持的输入类型「{value}」"));
            }
        }
        for value in &self.capabilities {
            if !MODEL_CAPABILITIES.contains(&value.as_str()) {
                return Err(format!("模型「{model_id}」包含不支持的能力「{value}」"));
            }
        }
        for value in &self.reasoning_efforts {
            if !MODEL_REASONING_EFFORTS.contains(&value.as_str()) {
                return Err(format!("模型「{model_id}」包含不支持的推理强度「{value}」"));
            }
        }
        Ok(())
    }
}

/// Provider configuration as persisted on disk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConfig {
    pub id: String,
    pub name: String,
    #[serde(default = "default_protocol")]
    pub protocol: Protocol,
    pub base_url: String,
    /// Base URLs configured per protocol; `base_url` mirrors the active one.
    #[serde(default)]
    pub base_urls: HashMap<String, String>,
    #[serde(default)]
    pub auth_mode: AuthMode,
    #[serde(default)]
    pub subscription_kind: Option<SubscriptionKind>,
    /// Key pool. Also reads the legacy single `apiKey` string field.
    #[serde(default, alias = "apiKey", deserialize_with = "deserialize_api_keys")]
    pub api_keys: Vec<String>,
    /// Subscription account metadata; raw tokens stay in the encrypted vault.
    #[serde(default)]
    pub accounts: Vec<AccountConfig>,
    #[serde(default)]
    pub models: Vec<String>,
    /// 最近一次从供应商获取到的完整模型列表，用于编辑时展示全部可勾选模型。
    #[serde(default)]
    pub available_models: Vec<String>,
    #[serde(default)]
    pub model_map: HashMap<String, String>,
    #[serde(default)]
    pub model_settings: HashMap<String, ModelSettings>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_accent")]
    pub accent: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub extra_body: HashMap<String, serde_json::Value>,
    /// 发往上游时使用的客户端标识策略。
    #[serde(default)]
    pub client_identity: ClientIdentity,
}

fn default_protocol() -> Protocol {
    Protocol::OpenAi
}

fn default_true() -> bool {
    true
}

fn default_accent() -> String {
    "#6E73F7".to_string()
}

impl ProviderConfig {
    /// Returns a view safe to expose over the management API (no raw key).
    pub fn to_public(&self) -> PublicProvider {
        let previews: Vec<String> = self
            .api_keys
            .iter()
            .filter_map(|key| mask_api_key(key))
            .collect();
        PublicProvider {
            id: self.id.clone(),
            name: self.name.clone(),
            protocol: self.protocol,
            base_url: self.base_url.clone(),
            base_urls: self.effective_base_urls(),
            auth_mode: self.auth_mode,
            subscription_kind: self.subscription_kind,
            has_api_key: !previews.is_empty(),
            api_key_preview: previews.first().cloned(),
            api_key_count: self.api_keys.len() as u64,
            api_key_previews: previews,
            accounts: self.accounts.iter().map(AccountConfig::to_public).collect(),
            models: self.models.len() as u64,
            model_names: self.models.clone(),
            available_models: self.available_models.clone(),
            model_map: self.model_map.clone(),
            model_settings: self.model_settings.clone(),
            enabled: self.enabled,
            accent: self.accent.clone(),
            headers: self.headers.clone(),
            extra_body: self.extra_body.clone(),
            client_identity: self.client_identity,
        }
    }

    /// Returns the configured base URL for every protocol, with the active
    /// `protocol` + `base_url` pair taking precedence.
    pub fn effective_base_urls(&self) -> HashMap<String, String> {
        let mut urls: HashMap<String, String> = self
            .base_urls
            .iter()
            .filter(|(_, value)| !value.trim().is_empty())
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        if !self.base_url.trim().is_empty() {
            urls.insert(self.protocol.as_str().to_string(), self.base_url.clone());
        }
        urls
    }

    /// Converts to the routing endpoint used by the forwarding layer.
    pub fn to_endpoint(&self) -> ProviderEndpoint {
        ProviderEndpoint {
            id: self.id.clone(),
            name: self.name.clone(),
            protocol: self.protocol,
            base_url: self.base_url.clone(),
            base_urls: self.effective_base_urls(),
            api_keys: self.api_keys.clone(),
            models: self.models.clone(),
            model_map: self.model_map.clone(),
            model_protocols: self
                .model_settings
                .iter()
                .filter_map(|(model, settings)| {
                    settings.protocol.map(|protocol| (model.clone(), protocol))
                })
                .collect(),
            model_client_identities: self
                .model_settings
                .iter()
                .filter_map(|(model, settings)| {
                    settings
                        .client_identity
                        .map(|identity| (model.clone(), identity))
                })
                .collect(),
            enabled: self.enabled,
            headers: self.headers.clone(),
            extra_body: self.extra_body.clone(),
            client_identity: self.client_identity,
        }
    }

    pub(crate) fn validate_fields(&self) -> Result<(), String> {
        if !is_valid_id(&self.id) {
            return Err(format!(
                "供应商 ID 不合法：仅支持 1 至 64 位 ASCII 字母、数字、点、下划线或连字符（{}）",
                self.id
            ));
        }
        if self.name.trim().is_empty() {
            return Err("供应商名称不能为空".to_string());
        }
        let url = self.base_url.trim();
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return Err(format!(
                "接口地址需以 http:// 或 https:// 开头（{}）",
                self.id
            ));
        }
        for (protocol, value) in &self.base_urls {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !matches!(
                protocol.as_str(),
                "openai" | "responses" | "anthropic" | "gemini"
            ) {
                return Err(format!("不支持的协议「{protocol}」"));
            }
            if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
                return Err(format!(
                    "接口地址（{protocol}）需以 http:// 或 https:// 开头"
                ));
            }
        }
        for (model_id, settings) in &self.model_settings {
            if model_id.trim().is_empty() {
                return Err("模型配置的模型 ID 不能为空".to_string());
            }
            settings.validate_for(model_id)?;
        }
        if self.auth_mode == AuthMode::Subscription {
            let Some(kind) = self.subscription_kind else {
                return Err("订阅认证需选择订阅类型（Claude Code 或 Codex）".to_string());
            };
            let mut account_ids = HashSet::with_capacity(self.accounts.len());
            for account in &self.accounts {
                if !is_valid_id(&account.id) {
                    return Err(format!("订阅账号 ID「{}」不合法", account.id));
                }
                if !account_ids.insert(account.id.as_str()) {
                    return Err(format!("订阅账号 ID「{}」重复", account.id));
                }
                if account.kind != kind {
                    return Err("订阅账号类型与供应商订阅类型不一致".to_string());
                }
                if account.label.trim().is_empty() {
                    return Err("订阅账号名称不能为空".to_string());
                }
            }
        }
        for (name, value) in &self.headers {
            if !is_valid_header_name(name) {
                return Err(format!("请求头名称「{name}」格式无效"));
            }
            if !is_valid_header_value(value) {
                return Err(format!("请求头「{name}」的值包含不支持的字符"));
            }
        }
        for raw_key in self.extra_body.keys() {
            let key = raw_key.strip_prefix('!').unwrap_or(raw_key);
            if key.trim().is_empty() {
                return Err("额外请求体字段名不能为空".to_string());
            }
            if RESERVED_EXTRA_BODY_KEYS
                .iter()
                .any(|reserved| reserved.eq_ignore_ascii_case(key))
            {
                return Err(format!("额外请求体不能包含受控字段「{key}」"));
            }
        }
        Ok(())
    }
}

fn is_valid_header_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn is_valid_header_value(value: &str) -> bool {
    value.chars().all(|c| c == '\t' || (' '..='~').contains(&c))
}

pub(crate) fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// Provider IDs shown in the editor: lowercase letters, digits, `.`, `_`, `-`.
pub fn is_valid_provider_id(id: &str) -> bool {
    let mut bytes = id.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    id.len() <= 64
        && (first.is_ascii_lowercase() || first.is_ascii_digit())
        && bytes.all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

/// 附加的网关访问密钥：带名称、模型范围与有效期，用于把网关分配给外部工具或其他调用方。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayKeyConfig {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub key: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 模型范围：精确模型 ID、前缀通配 `provider/*` 或 `*`；空数组表示不限制。
    #[serde(default)]
    pub allowed_models: Vec<String>,
    /// 过期时间（Unix 毫秒）；为空表示长期有效。
    #[serde(default)]
    pub expires_at_ms: Option<i64>,
    #[serde(default)]
    pub created_at_ms: i64,
}

const GATEWAY_KEY_MAX_MODELS: usize = 64;

impl GatewayKeyConfig {
    /// 返回清理空白后的副本。
    pub fn normalized(mut self) -> Self {
        self.id = self.id.trim().to_string();
        self.name = self.name.trim().to_string();
        self.key = self.key.trim().to_string();
        let mut patterns: Vec<String> = Vec::new();
        for raw in self.allowed_models {
            let pattern = raw.trim().to_string();
            if !pattern.is_empty() && !patterns.contains(&pattern) {
                patterns.push(pattern);
            }
        }
        self.allowed_models = patterns;
        self
    }

    pub fn validate(&self) -> Result<(), String> {
        if !is_valid_id(self.id.trim()) {
            return Err(format!("网关密钥 ID「{}」不合法", self.id));
        }
        let name = self.name.trim();
        if name.is_empty() {
            return Err("网关密钥名称不能为空".to_string());
        }
        if name.chars().count() > 48 {
            return Err("网关密钥名称不能超过 48 个字符".to_string());
        }
        let key = self.key.trim();
        if key.is_empty() {
            return Err(format!("网关密钥「{name}」的密钥值为空"));
        }
        if key.len() > 256 || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(format!("网关密钥「{name}」的密钥格式无效"));
        }
        if self.allowed_models.len() > GATEWAY_KEY_MAX_MODELS {
            return Err(format!(
                "网关密钥「{name}」最多允许 {GATEWAY_KEY_MAX_MODELS} 个模型范围"
            ));
        }
        for raw in &self.allowed_models {
            let pattern = raw.trim();
            if pattern.is_empty()
                || pattern.len() > 128
                || pattern.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                return Err(format!("网关密钥「{name}」的模型范围「{raw}」无效"));
            }
        }
        if self.expires_at_ms.is_some_and(|value| value <= 0) {
            return Err(format!("网关密钥「{name}」的过期时间无效"));
        }
        Ok(())
    }

    /// 截止时间已到（`expiresAtMs` 为空表示长期有效）。
    pub fn is_expired(&self, now_ms: i64) -> bool {
        self.expires_at_ms.is_some_and(|value| value <= now_ms)
    }

    /// 判断请求的模型是否在密钥的模型范围内。
    pub fn allows_model(&self, model: &str) -> bool {
        if self.allowed_models.is_empty() {
            return true;
        }
        let model = model.trim();
        self.allowed_models.iter().any(|pattern| {
            let pattern = pattern.trim();
            if pattern == "*" {
                return true;
            }
            match pattern.strip_suffix('*') {
                Some(prefix) => model.starts_with(prefix),
                None => model == pattern,
            }
        })
    }
}

/// Gateway listener settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayConfig {
    #[serde(default = "default_bind")]
    pub bind: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_timeout")]
    pub request_timeout_secs: u64,
    /// Client API key required by the inference endpoints (`/v1`, `/v1beta`).
    /// Generated on first load; `None` disables client auth for legacy/manual configs.
    #[serde(default)]
    pub api_key: Option<String>,
    /// 附加的命名网关密钥，可按模型范围与有效期授权给外部调用方。
    #[serde(default)]
    pub keys: Vec<GatewayKeyConfig>,
}

fn default_bind() -> String {
    "127.0.0.1".to_string()
}

fn default_port() -> u16 {
    3426
}

fn default_timeout() -> u64 {
    120
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            bind: default_bind(),
            port: default_port(),
            request_timeout_secs: default_timeout(),
            api_key: None,
            keys: Vec::new(),
        }
    }
}

/// Provider shape returned by `/api/providers` — never leaks the raw key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicProvider {
    pub id: String,
    pub name: String,
    pub protocol: Protocol,
    pub base_url: String,
    pub base_urls: HashMap<String, String>,
    pub auth_mode: AuthMode,
    pub subscription_kind: Option<SubscriptionKind>,
    pub has_api_key: bool,
    pub api_key_preview: Option<String>,
    pub api_key_count: u64,
    pub api_key_previews: Vec<String>,
    pub accounts: Vec<PublicAccount>,
    pub models: u64,
    pub model_names: Vec<String>,
    pub available_models: Vec<String>,
    pub model_map: HashMap<String, String>,
    pub model_settings: HashMap<String, ModelSettings>,
    pub enabled: bool,
    pub accent: String,
    pub headers: HashMap<String, String>,
    pub extra_body: HashMap<String, serde_json::Value>,
    pub client_identity: ClientIdentity,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_never_exposes_full_key() {
        assert_eq!(mask_api_key("sk-1234567890abcd"), Some("sk-...abcd".into()));
        assert_eq!(mask_api_key("abcd"), Some("****".into()));
        assert_eq!(mask_api_key("   "), None);
        let pub_p = ProviderConfig {
            id: "demo".into(),
            name: "Demo".into(),
            protocol: Protocol::OpenAi,
            base_url: "https://example.com/v1".into(),
            base_urls: HashMap::new(),
            auth_mode: AuthMode::ApiKey,
            subscription_kind: None,
            api_keys: vec!["sk-secret".into()],
            accounts: vec![],
            models: vec![],
            available_models: Vec::new(),
            model_map: HashMap::new(),
            model_settings: HashMap::new(),
            enabled: true,
            accent: default_accent(),
            headers: HashMap::new(),
            extra_body: HashMap::new(),
            client_identity: ClientIdentity::Passthrough,
        }
        .to_public();
        let json = serde_json::to_string(&pub_p).unwrap();
        assert!(!json.contains("sk-secret"));
        assert_eq!(pub_p.api_key_count, 1);
        assert_eq!(pub_p.api_key_previews, vec!["sk-...cret".to_string()]);
    }

    #[test]
    fn legacy_single_api_key_deserializes_into_key_pool() {
        let legacy = r#"{"id":"old","name":"Old","protocol":"openai","baseUrl":"https://example.com/v1","apiKey":"sk-legacy","fallbacks":["gone"]}"#;
        let cfg: ProviderConfig = serde_json::from_str(legacy).unwrap();
        assert_eq!(cfg.api_keys, vec!["sk-legacy".to_string()]);
        assert!(cfg.headers.is_empty());
        assert!(cfg.extra_body.is_empty());
    }

    #[test]
    fn headers_and_extra_body_are_validated() {
        let mut p = ProviderConfig {
            id: "demo".into(),
            name: "Demo".into(),
            protocol: Protocol::OpenAi,
            base_url: "https://example.com/v1".into(),
            base_urls: HashMap::new(),
            auth_mode: AuthMode::ApiKey,
            subscription_kind: None,
            api_keys: vec![],
            accounts: vec![],
            models: vec![],
            available_models: Vec::new(),
            model_map: HashMap::new(),
            model_settings: HashMap::new(),
            enabled: true,
            accent: default_accent(),
            headers: HashMap::from([("X-Trace".to_string(), "on".to_string())]),
            extra_body: HashMap::from([("service_tier".to_string(), serde_json::json!("flex"))]),
            client_identity: ClientIdentity::Passthrough,
        };
        assert!(p.validate_fields().is_ok());

        p.headers = HashMap::from([("Bad Header".to_string(), "x".to_string())]);
        assert!(p.validate_fields().unwrap_err().contains("请求头名称"));
        p.headers.clear();

        p.extra_body = HashMap::from([("!model".to_string(), serde_json::json!("x"))]);
        assert!(p.validate_fields().unwrap_err().contains("受控字段"));
    }

    #[test]
    fn subscription_provider_validation_checks_kind_and_accounts() {
        let mut p = ProviderConfig {
            id: "sub".into(),
            name: "Sub".into(),
            protocol: Protocol::Anthropic,
            base_url: "https://api.anthropic.com".into(),
            base_urls: HashMap::new(),
            auth_mode: AuthMode::Subscription,
            subscription_kind: None,
            api_keys: vec![],
            accounts: vec![],
            models: vec![],
            available_models: Vec::new(),
            model_map: HashMap::new(),
            model_settings: HashMap::new(),
            enabled: true,
            accent: default_accent(),
            headers: HashMap::new(),
            extra_body: HashMap::new(),
            client_identity: ClientIdentity::Passthrough,
        };
        assert!(p.validate_fields().unwrap_err().contains("订阅类型"));

        p.subscription_kind = Some(SubscriptionKind::ClaudeCode);
        assert!(p.validate_fields().is_ok());

        let account = AccountConfig {
            id: "acct_1".into(),
            kind: SubscriptionKind::Codex,
            label: "wrong kind".into(),
            email: None,
            plan: None,
            enabled: true,
            status: AccountStatus::Active,
            expires_at_ms: 0,
            last_error: None,
            quota: None,
            created_at_ms: 0,
            updated_at_ms: 0,
        };
        p.accounts = vec![account.clone()];
        assert!(p.validate_fields().unwrap_err().contains("类型"));

        let mut valid = account;
        valid.kind = SubscriptionKind::ClaudeCode;
        valid.label = "a@example.com".into();
        p.accounts = vec![valid.clone()];
        assert!(p.validate_fields().is_ok());

        p.accounts.push(valid);
        assert!(p.validate_fields().unwrap_err().contains("重复"));
    }

    #[test]
    fn base_urls_and_model_settings_are_validated_and_exposed() {
        let mut p: ProviderConfig = serde_json::from_str(
            r#"{
                "id":"deepseek",
                "name":"DeepSeek",
                "protocol":"openai",
                "baseUrl":"https://api.deepseek.com/v1",
                "baseUrls":{
                    "openai":"https://api.deepseek.com/v1",
                    "anthropic":"https://api.deepseek.com/anthropic"
                },
                "modelSettings":{
                    "deepseek-chat":{
                        "contextWindow":128000,
                        "maxOutput":8192,
                        "priceInput":0.28,
                        "priceOutput":0.42,
                        "inputTypes":["text","image"],
                        "capabilities":["tools","reasoning"],
                        "reasoningEfforts":["low","high"]
                    }
                }
            }"#,
        )
        .unwrap();
        assert!(p.validate_fields().is_ok());
        let public = p.to_public();
        assert_eq!(
            public.base_urls.get("anthropic").map(String::as_str),
            Some("https://api.deepseek.com/anthropic")
        );
        let settings = public.model_settings.get("deepseek-chat").unwrap();
        assert_eq!(settings.context_window, Some(128000));
        assert_eq!(settings.input_types, vec!["text", "image"]);

        p.base_urls
            .insert("anthropic".into(), "ftp://invalid".into());
        assert!(p.validate_fields().unwrap_err().contains("接口地址"));

        p.base_urls.clear();
        p.model_settings
            .get_mut("deepseek-chat")
            .unwrap()
            .reasoning_efforts = vec!["ultra".into()];
        assert!(p.validate_fields().unwrap_err().contains("推理强度"));

        let mut normalized = ModelSettings {
            input_types: vec!["text".into(), "image".into(), "text".into()],
            capabilities: vec!["tools".into(), " tools ".into()],
            reasoning_efforts: vec!["low".into(), "high".into()],
            ..ModelSettings::default()
        }
        .normalized();
        assert_eq!(normalized.input_types, vec!["text", "image"]);
        assert_eq!(normalized.capabilities, vec!["tools"]);
        normalized.price_input = Some(f64::NAN);
        assert!(normalized
            .validate_for("m")
            .unwrap_err()
            .contains("输入价格"));
    }

    #[test]
    fn model_client_identity_reaches_public_view_and_endpoint() {
        let p: ProviderConfig = serde_json::from_str(
            r#"{
                "id":"relay",
                "name":"Relay",
                "protocol":"openai",
                "baseUrl":"https://relay.example/v1",
                "clientIdentity":"codex",
                "modelSettings":{
                    "gpt-6":{"clientIdentity":"claude-code"},
                    "gpt-5":{"contextWindow":128000}
                }
            }"#,
        )
        .unwrap();
        assert!(p.validate_fields().is_ok());
        assert_eq!(
            p.to_public().model_settings["gpt-6"].client_identity,
            Some(ClientIdentity::ClaudeCode)
        );
        assert_eq!(p.to_public().model_settings["gpt-5"].client_identity, None);

        let endpoint = p.to_endpoint();
        assert_eq!(endpoint.client_identity, ClientIdentity::Codex);
        assert_eq!(
            endpoint.model_client_identities.get("gpt-6"),
            Some(&ClientIdentity::ClaudeCode)
        );
        assert!(!endpoint.model_client_identities.contains_key("gpt-5"));
    }

    #[test]
    fn legacy_provider_exposes_active_base_url_and_provider_id_rules() {
        let legacy = r#"{"id":"old","name":"Old","protocol":"anthropic","baseUrl":"https://api.anthropic.com"}"#;
        let p: ProviderConfig = serde_json::from_str(legacy).unwrap();
        assert!(p.base_urls.is_empty());
        assert!(p.model_settings.is_empty());
        assert_eq!(
            p.to_public().base_urls.get("anthropic").map(String::as_str),
            Some("https://api.anthropic.com")
        );

        assert!(is_valid_provider_id("deepseek.v3_main-1"));
        assert!(!is_valid_provider_id("DeepSeek"));
        assert!(!is_valid_provider_id(".hidden"));
        assert!(!is_valid_provider_id("with space"));
    }

    #[test]
    fn gateway_key_validation_and_model_patterns() {
        let mut key = GatewayKeyConfig {
            id: "gk-1".into(),
            name: " 外部工具 ".into(),
            key: "sk-abc123".into(),
            enabled: true,
            allowed_models: vec![" a/* ".into(), "a/m1".into(), "a/*".into()],
            expires_at_ms: None,
            created_at_ms: 0,
        }
        .normalized();
        assert_eq!(key.name, "外部工具");
        assert_eq!(key.allowed_models, vec!["a/*", "a/m1"]);
        assert!(key.validate().is_ok());
        assert!(key.allows_model("a/m2"));
        assert!(!key.allows_model("b/m2"));

        key.allowed_models = vec!["b/m1".into()];
        assert!(!key.allows_model("a/m1"));
        assert!(key.allows_model("b/m1"));

        key.allowed_models = vec!["*".into()];
        assert!(key.allows_model("anything"));

        key.allowed_models = vec![];
        assert!(key.allows_model("anything"));
        assert!(!key.is_expired(10));
        key.expires_at_ms = Some(10);
        assert!(key.is_expired(10));
        key.expires_at_ms = None;

        key.allowed_models = vec!["bad model".into()];
        assert!(key.validate().unwrap_err().contains("模型范围"));
        key.allowed_models = vec![];
        key.name = " ".into();
        assert!(key.validate().unwrap_err().contains("名称"));
        key.name = "外部工具".into();
        key.id = "Bad ID".into();
        assert!(key.validate().is_err());
        key.id = "gk-1".into();
        key.expires_at_ms = Some(0);
        assert!(key.validate().unwrap_err().contains("过期时间"));
    }
}
