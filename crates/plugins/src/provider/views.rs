//! Provider view models shared by the provider manager and the gateway API.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Protocol of an AgentX provider an OpenCode plugin model is served on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginProtocol {
    Anthropic,
    Responses,
    #[serde(alias = "openai")]
    Chat,
}

impl PluginProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            PluginProtocol::Anthropic => "anthropic",
            PluginProtocol::Responses => "responses",
            PluginProtocol::Chat => "chat",
        }
    }
}

/// Where an AI SDK package sends a model by default (Magpie's `npmBase`).
pub fn npm_base(npm: &str) -> Option<&'static str> {
    match npm {
        "@ai-sdk/anthropic" => Some("https://api.anthropic.com/v1"),
        "@ai-sdk/openai" => Some("https://api.openai.com/v1"),
        "@ai-sdk/google" => Some("https://generativelanguage.googleapis.com/v1beta"),
        "@ai-sdk/github-copilot" => Some("https://api.githubcopilot.com"),
        "@ai-sdk/xai" => Some("https://api.x.ai/v1"),
        "@ai-sdk/mistral" => Some("https://api.mistral.ai/v1"),
        "@ai-sdk/groq" => Some("https://api.groq.com/openai/v1"),
        "@ai-sdk/deepseek" => Some("https://api.deepseek.com/v1"),
        _ => None,
    }
}

fn copilot_protocol(model: &str) -> PluginProtocol {
    let digits: String = model
        .strip_prefix("gpt-")
        .map(|rest| rest.chars().take_while(|ch| ch.is_ascii_digit()).collect())
        .unwrap_or_default();
    match digits.parse::<u32>() {
        Ok(major) if major >= 5 && !model.starts_with("gpt-5-mini") => PluginProtocol::Responses,
        _ => PluginProtocol::Chat,
    }
}

/// The AgentX protocol a plugin model is served on, mirroring Magpie's
/// `pluginProtocol`. `None` for APIs AgentX can't relay (`@ai-sdk/google`,
/// which Magpie serves through its Gemini Code Assist envelope).
pub fn model_protocol(model: &ProviderModelView) -> Option<PluginProtocol> {
    match model.npm.as_str() {
        "@ai-sdk/anthropic" | "@ai-sdk/google-vertex/anthropic" => Some(PluginProtocol::Anthropic),
        "@ai-sdk/openai" | "@ai-sdk/azure" => Some(PluginProtocol::Responses),
        "@ai-sdk/github-copilot" => {
            let api = if model.api_id.trim().is_empty() {
                model.id.as_str()
            } else {
                model.api_id.as_str()
            };
            Some(copilot_protocol(api))
        }
        "@ai-sdk/google" => None,
        _ => Some(PluginProtocol::Chat),
    }
}

/// A provider option (`auth.options`) switch declared by a plugin.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderOptionView {
    pub key: String,
    pub label: String,
    pub description: String,
    pub default: bool,
    pub value: bool,
    pub confirm: String,
    pub filters_models: bool,
    pub placement: String,
}

/// One account's check-in result for a Beijing day.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCheckinRecord {
    pub provider: String,
    pub account: String,
    pub day: String,
    /// `claimed` | `done` | `ineligible` | `inactive` | `captcha` | `action_required` | `failed`
    pub outcome: String,
    #[serde(default)]
    pub credit: f64,
    #[serde(default)]
    pub streak: i64,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub until: String,
    #[serde(default)]
    pub checked_at: u64,
}

/// A provider the host listed, as shown on the Providers page.
/// Per-model overrides saved for a subscription provider model.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelSettings {
    /// 固定该模型使用的请求协议；缺省时按模型 npm 自动推导。
    #[serde(default)]
    pub protocol: Option<PluginProtocol>,
    #[serde(default)]
    pub client_identity: Option<agentx_core::ClientIdentity>,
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
    #[serde(default)]
    pub aliases: Vec<String>,
}

fn normalize_setting_values(values: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for raw in values {
        let value = raw.trim().to_string();
        if !value.is_empty() && !out.contains(&value) {
            out.push(value);
        }
    }
    out
}

impl ProviderModelSettings {
    pub fn normalized(mut self) -> Self {
        self.input_types = normalize_setting_values(self.input_types);
        self.capabilities = normalize_setting_values(self.capabilities);
        self.reasoning_efforts = normalize_setting_values(self.reasoning_efforts);
        self.aliases = normalize_setting_values(self.aliases);
        self
    }

    pub fn validate(&self, model_id: &str) -> Result<(), String> {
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
                    return Err(format!("模型「{model_id}」{label}格式无效"));
                }
            }
        }
        let allowed = |value: &str, list: &[&str]| list.contains(&value);
        for value in &self.input_types {
            if !allowed(value, &["text", "image", "audio", "video", "pdf"]) {
                return Err(format!("模型「{model_id}」输入类型无效：{value}"));
            }
        }
        for value in &self.capabilities {
            if !allowed(
                value,
                &[
                    "tools",
                    "structured_output",
                    "reasoning",
                    "prompt_cache",
                    "web_search",
                    "image_generation",
                    "video_generation",
                    "speech_to_text",
                    "text_to_speech",
                ],
            ) {
                return Err(format!("模型「{model_id}」模型能力无效：{value}"));
            }
        }
        for value in &self.reasoning_efforts {
            if !allowed(value, &["off", "low", "medium", "high", "max"]) {
                return Err(format!("模型「{model_id}」推理强度无效：{value}"));
            }
        }
        for alias in &self.aliases {
            if alias.len() > 200 {
                return Err(format!("模型「{model_id}」映射别名过长"));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderView {
    pub id: String,
    pub spec: String,
    pub name: String,
    pub npm: String,
    pub api: String,
    pub icon: String,
    pub website: String,
    pub keys_url: String,
    pub signed_in: bool,
    /// Whether this provider is enabled in the providers list and routing.
    pub enabled: bool,
    pub usage: bool,
    pub checkin: bool,
    pub auto_checkin: bool,
    pub options: Vec<ProviderOptionView>,
    pub methods: Vec<ProviderMethodView>,
    pub accounts: Vec<ProviderAccountView>,
    pub models: Vec<ProviderModelView>,
    pub list_error: String,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub model_settings: HashMap<String, ProviderModelSettings>,
    /// 手动添加、不在插件目录里的模型 ID。
    #[serde(default)]
    pub extra_models: Vec<String>,
    /// 发往上游的自定义请求头。
    #[serde(default)]
    pub headers: HashMap<String, String>,
    /// 合并进上游请求体的额外 JSON 字段。
    #[serde(default)]
    pub extra_body: HashMap<String, serde_json::Value>,
    /// 发往上游时使用的客户端标识策略。
    #[serde(default)]
    pub client_identity: agentx_core::ClientIdentity,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderMethodView {
    pub index: usize,
    #[serde(rename = "type")]
    pub kind: String,
    pub label: String,
    pub placeholder: String,
    pub keyless: bool,
    pub key_asked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountLapse {
    pub since: u64,
    pub source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountView {
    pub key: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub account_id: String,
    pub plan: String,
    pub hint: String,
    pub label: String,
    pub models: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkin_record: Option<ProviderCheckinRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lapsed: Option<ProviderAccountLapse>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelView {
    pub id: String,
    pub name: String,
    pub npm: String,
    pub url: String,
    pub api_id: String,
    pub context: u64,
    pub output: u64,
    pub reasoning: bool,
    pub image: bool,
    pub inputs: Vec<String>,
    pub variants: Vec<String>,
    /// Whether AgentX exposes this model to agents and routing.
    pub selected: bool,
    pub free: bool,
    pub rate: f64,
    /// 折扣前的倍率，0 表示无折扣。
    #[serde(default)]
    pub rate_was: f64,
    pub tag: String,
    /// AgentX protocol this model is served on (`anthropic` / `chat` /
    /// `responses`), empty when unsupported.
    pub protocol: String,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderLoadError {
    pub spec: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCatalog {
    /// `unloaded` | `starting` | `ready` | `error`
    pub state: String,
    pub error: Option<String>,
    pub runtime: Option<String>,
    pub providers: Vec<ProviderView>,
    pub load_errors: Vec<ProviderLoadError>,
    /// 后台正在准备宿主或刷新列表；已有缓存目录时可先展示缓存内容。
    #[serde(default)]
    pub refreshing: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInAuthorizeView {
    pub session: String,
    pub flow: String,
    pub url: String,
    pub instructions: String,
    pub opened: bool,
    pub parallel: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInStatus {
    pub session: String,
    /// `waiting` | `ok` | `error` | `cancelled`
    pub status: String,
    pub error: Option<String>,
}
