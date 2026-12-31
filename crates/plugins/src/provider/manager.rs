//! Built-in subscription provider adapters (WorkBuddy AI, WorkBuddy,
//! QwenWork, QwenWork Intl) running in the provider host under Node.
//!
//! [`ProviderManager`] owns one host process loaded with the two built-in
//! adapters, caches the providers/models the host lists and drives the
//! sign-in flows (`prompt` / `validate` / `authorize` / `callback` /
//! `apiKey`).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::store::PluginStore;

use super::host::{HostMessage, ProviderHost};
use super::node;

const HOST_JS: &str = include_str!("../../assets/provider-host/host.js");
const NODE_SHIM_JS: &str = include_str!("../../assets/provider-host/node-shim.mjs");
const PI_JS: &str = include_str!("../../assets/provider-host/pi.js");

const WORKBUDDY_SPEC: &str = "@magpie-community/opencode-workbuddy-auth";
const WORKBUDDY_FILES: &[(&str, &str)] = &[
    (
        "index.mjs",
        include_str!("../../assets/providers/opencode-workbuddy-auth/index.mjs"),
    ),
    (
        "opencode.mjs",
        include_str!("../../assets/providers/opencode-workbuddy-auth/opencode.mjs"),
    ),
    (
        "package.json",
        include_str!("../../assets/providers/opencode-workbuddy-auth/package.json"),
    ),
];

const QODER_SPEC: &str = "@magpie-community/opencode-qoder-auth";
const QODER_FILES: &[(&str, &str)] = &[
    (
        "index.mjs",
        include_str!("../../assets/providers/opencode-qoder-auth/index.mjs"),
    ),
    (
        "opencode.mjs",
        include_str!("../../assets/providers/opencode-qoder-auth/opencode.mjs"),
    ),
    (
        "package.json",
        include_str!("../../assets/providers/opencode-qoder-auth/package.json"),
    ),
];

const CODEARTS_SPEC: &str = "@magpie-community/opencode-codearts-auth";
const CODEARTS_FILES: &[(&str, &str)] = &[
    (
        "index.mjs",
        include_str!("../../assets/providers/opencode-codearts-auth/index.mjs"),
    ),
    (
        "opencode.mjs",
        include_str!("../../assets/providers/opencode-codearts-auth/opencode.mjs"),
    ),
    (
        "package.json",
        include_str!("../../assets/providers/opencode-codearts-auth/package.json"),
    ),
    (
        "client-profile.mjs",
        include_str!("../../assets/providers/opencode-codearts-auth/client-profile.mjs"),
    ),
];

const RACCOON_SPEC: &str = "@magpie-community/opencode-raccoon-auth";
const RACCOON_FILES: &[(&str, &str)] = &[
    (
        "index.mjs",
        include_str!("../../assets/providers/opencode-raccoon-auth/index.mjs"),
    ),
    (
        "opencode.mjs",
        include_str!("../../assets/providers/opencode-raccoon-auth/opencode.mjs"),
    ),
    (
        "package.json",
        include_str!("../../assets/providers/opencode-raccoon-auth/package.json"),
    ),
];

const SENSENOVA_SPEC: &str = "@magpie-community/opencode-sensenova-auth";
const SENSENOVA_FILES: &[(&str, &str)] = &[
    (
        "index.mjs",
        include_str!("../../assets/providers/opencode-sensenova-auth/index.mjs"),
    ),
    (
        "opencode.mjs",
        include_str!("../../assets/providers/opencode-sensenova-auth/opencode.mjs"),
    ),
    (
        "package.json",
        include_str!("../../assets/providers/opencode-sensenova-auth/package.json"),
    ),
    (
        "browser-runtime.mjs",
        include_str!("../../assets/providers/opencode-sensenova-auth/browser-runtime.mjs"),
    ),
    (
        "proc.mjs",
        include_str!("../../assets/providers/opencode-sensenova-auth/proc.mjs"),
    ),
    (
        "lib/browser.mjs",
        include_str!("../../assets/providers/opencode-sensenova-auth/lib/browser.mjs"),
    ),
    (
        "lib/context-guard.mjs",
        include_str!("../../assets/providers/opencode-sensenova-auth/lib/context-guard.mjs"),
    ),
    (
        "lib/dpapi.mjs",
        include_str!("../../assets/providers/opencode-sensenova-auth/lib/dpapi.mjs"),
    ),
    (
        "lib/keys.mjs",
        include_str!("../../assets/providers/opencode-sensenova-auth/lib/keys.mjs"),
    ),
    (
        "lib/models.mjs",
        include_str!("../../assets/providers/opencode-sensenova-auth/lib/models.mjs"),
    ),
    (
        "lib/password.mjs",
        include_str!("../../assets/providers/opencode-sensenova-auth/lib/password.mjs"),
    ),
    (
        "lib/pkce.mjs",
        include_str!("../../assets/providers/opencode-sensenova-auth/lib/pkce.mjs"),
    ),
    (
        "lib/protocol.mjs",
        include_str!("../../assets/providers/opencode-sensenova-auth/lib/protocol.mjs"),
    ),
    (
        "lib/quota.mjs",
        include_str!("../../assets/providers/opencode-sensenova-auth/lib/quota.mjs"),
    ),
];

/// Subscription providers available in AntX.
const BUILTIN_PROVIDER_IDS: [&str; 7] = [
    "workbuddy-ai",
    "workbuddy",
    "qwenwork",
    "qwenwork-intl",
    "codearts",
    "raccoon",
    "sensenova-token-plan",
];

struct BuiltinPackage {
    spec: &'static str,
    folder: &'static str,
    files: &'static [(&'static str, &'static str)],
}

fn builtin_packages() -> [BuiltinPackage; 5] {
    [
        BuiltinPackage {
            spec: WORKBUDDY_SPEC,
            folder: "opencode-workbuddy-auth",
            files: WORKBUDDY_FILES,
        },
        BuiltinPackage {
            spec: QODER_SPEC,
            folder: "opencode-qoder-auth",
            files: QODER_FILES,
        },
        BuiltinPackage {
            spec: CODEARTS_SPEC,
            folder: "opencode-codearts-auth",
            files: CODEARTS_FILES,
        },
        BuiltinPackage {
            spec: RACCOON_SPEC,
            folder: "opencode-raccoon-auth",
            files: RACCOON_FILES,
        },
        BuiltinPackage {
            spec: SENSENOVA_SPEC,
            folder: "opencode-sensenova-auth",
            files: SENSENOVA_FILES,
        },
    ]
}

/// Protocol of an AntX provider an OpenCode plugin model is served on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginProtocol {
    Anthropic,
    Responses,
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

/// The AntX protocol a plugin model is served on, mirroring Magpie's
/// `pluginProtocol`. `None` for APIs AntX can't relay (`@ai-sdk/google`,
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
#[derive(Debug, Clone, Serialize, Default)]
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
        self
    }

    pub fn validate(&self, model_id: &str) -> Result<(), String> {
        if self.context_window == Some(0) {
            return Err(format!("模型「{model_id}」上下文窗口需为正整数"));
        }
        if self.max_output == Some(0) {
            return Err(format!("模型「{model_id}」最大输出需为正整数"));
        }
        for (label, value) in [("输入价格", self.price_input), ("输出价格", self.price_output)] {
            if let Some(price) = value {
                if !price.is_finite() || price < 0.0 {
                    return Err(format!("模型「{model_id}」{label}格式无效"));
                }
            }
        }
        let allowed = |value: &str, list: &[&str]| list.contains(&value);
        for value in &self.input_types {
            if !allowed(
                value,
                &["text", "image", "audio", "video", "pdf"],
            ) {
                return Err(format!("模型「{model_id}」输入类型无效：{value}"));
            }
        }
        for value in &self.capabilities {
            if !allowed(
                value,
                &["tools", "structured_output", "reasoning", "prompt_cache", "web_search"],
            ) {
                return Err(format!("模型「{model_id}」模型能力无效：{value}"));
            }
        }
        for value in &self.reasoning_efforts {
            if !allowed(value, &["off", "low", "medium", "high", "max"]) {
                return Err(format!("模型「{model_id}」推理强度无效：{value}"));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Default)]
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
}

#[derive(Debug, Clone, Serialize, Default)]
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

#[derive(Debug, Clone, Serialize, Default)]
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

#[derive(Debug, Clone, Serialize, Default)]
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
    /// Whether AntX exposes this model to agents and routing.
    pub selected: bool,
    pub free: bool,
    pub rate: f64,
    pub tag: String,
    /// AntX protocol this model is served on (`anthropic` / `chat` /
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
}

#[derive(Clone)]
struct HostState {
    host: Arc<ProviderHost>,
    signature: String,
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

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ProviderPrefs {
    #[serde(default)]
    options: HashMap<String, HashMap<String, bool>>,
    /// Provider id → exposed model ids; absent means every listed model.
    #[serde(default)]
    models: HashMap<String, Vec<String>>,
    #[serde(default)]
    checkins: HashMap<String, ProviderCheckinRecord>,
    #[serde(default)]
    auto_checkin: HashMap<String, bool>,
    /// Provider id → model id → per-model overrides.
    #[serde(default)]
    model_settings: HashMap<String, HashMap<String, ProviderModelSettings>>,
    /// `provider|account` → persisted sign-in lapse state.
    #[serde(default)]
    lapsed: HashMap<String, ProviderAccountLapse>,
}

struct ProviderInner {
    config_dir: PathBuf,
    prefs_path: PathBuf,
    prefs: StdMutex<ProviderPrefs>,
    host: StdMutex<Option<HostState>>,
    catalog: RwLock<ProviderCatalog>,
    signins: StdMutex<HashMap<String, SignInStatus>>,
    sync_lock: tokio::sync::Mutex<()>,
    syncing: AtomicBool,
}

#[derive(Clone)]
pub struct ProviderManager {
    inner: Arc<ProviderInner>,
}

#[derive(Debug, Clone)]
struct ProviderEntry {
    spec: String,
    target: PathBuf,
    options: Option<Value>,
}

impl ProviderManager {
    pub fn new(config_dir: PathBuf) -> Self {
        let prefs_path = config_dir.join("plugins").join("provider-prefs.json");
        let prefs = load_prefs(&prefs_path);
        Self {
            inner: Arc::new(ProviderInner {
                config_dir,
                prefs_path,
                prefs: StdMutex::new(prefs),
                host: StdMutex::new(None),
                catalog: RwLock::new(ProviderCatalog {
                    state: "unloaded".into(),
                    ..Default::default()
                }),
                signins: StdMutex::new(HashMap::new()),
                sync_lock: tokio::sync::Mutex::new(()),
                syncing: AtomicBool::new(false),
            }),
        }
    }

    fn prefs_snapshot(&self) -> ProviderPrefs {
        self.inner
            .prefs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn commit_prefs(&self, next: &ProviderPrefs) -> Result<(), String> {
        save_prefs(&self.inner.prefs_path, next)?;
        *self
            .inner
            .prefs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = next.clone();
        Ok(())
    }

    fn apply_preferences(&self, providers: &mut [ProviderView]) {
        let prefs = self.prefs_snapshot();
        let today = beijing_day(now_ms());
        for provider in providers {
            if let Some(values) = prefs.options.get(&provider.id) {
                for option in &mut provider.options {
                    if let Some(value) = values.get(&option.key) {
                        option.value = *value;
                    }
                }
            }
            if let Some(selected) = prefs.models.get(&provider.id) {
                for model in &mut provider.models {
                    model.selected = selected.iter().any(|id| id == &model.id);
                }
            } else {
                for model in &mut provider.models {
                    model.selected = true;
                }
            }
            provider.auto_checkin = prefs.auto_checkin.get(&provider.id).copied().unwrap_or(false);
            provider.model_settings = prefs
                .model_settings
                .get(&provider.id)
                .cloned()
                .unwrap_or_default();
            for account in &mut provider.accounts {
                let key = checkin_key(&provider.id, &account.key);
                account.checkin_record = prefs
                    .checkins
                    .get(&key)
                    .filter(|record| record.day == today)
                    .cloned();
                account.lapsed = prefs.lapsed.get(&key).cloned();
            }
        }
    }

    fn refresh_catalog_preferences(&self) {
        let mut catalog = self.catalog();
        self.apply_preferences(&mut catalog.providers);
        self.set_catalog(catalog);
    }

    /// Snapshot for the management API.
    pub fn catalog(&self) -> ProviderCatalog {
        self.inner
            .catalog
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Whether the running host matches the provider plugins currently
    /// installed and enabled.
    pub fn is_current(&self, store: &PluginStore) -> bool {
        let Ok(entries) = provider_entries(store) else {
            return false;
        };
        let signature = entries_signature(&entries);
        let host = self
            .inner
            .host
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match host.as_ref() {
            Some(state) => state.signature == signature && state.host.is_alive(),
            None => {
                entries.is_empty() && self.catalog().state == "ready"
            }
        }
    }

    /// Starts a background sync when the installed provider plugins no
    /// longer match the running host. Safe to call from request handlers.
    pub fn kick(&self, store: &PluginStore, client: &reqwest::Client) {
        if self.is_current(store) {
            return;
        }
        if self.inner.syncing.swap(true, Ordering::SeqCst) {
            return;
        }
        {
            let mut catalog = self
                .inner
                .catalog
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            catalog.state = "starting".into();
            catalog.error = None;
        }
        let manager = self.clone();
        let store = store.clone();
        let client = client.clone();
        tokio::spawn(async move {
            manager.sync(&store, &client).await;
            manager.inner.syncing.store(false, Ordering::SeqCst);
        });
    }

    /// (Re)loads the host with the provider plugins installed in `store`
    /// and lists their providers and models.
    pub async fn sync(&self, store: &PluginStore, client: &reqwest::Client) -> ProviderCatalog {
        let _guard = self.inner.sync_lock.lock().await;
        let entries = match provider_entries(store) {
            Ok(entries) => entries,
            Err(err) => {
                self.set_catalog(ProviderCatalog {
                    state: "error".into(),
                    error: Some(err),
                    ..Default::default()
                });
                return self.catalog();
            }
        };
        let signature = entries_signature(&entries);
        {
            let host = self
                .inner
                .host
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(state) = host.as_ref() {
                if state.signature == signature && state.host.is_alive() {
                    return self.catalog();
                }
            }
        }
        // Stop the previous host outside the lock (its stop awaits).
        let old = self
            .inner
            .host
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(old) = old {
            old.host.stop().await;
        }
        {
            self.inner
                .signins
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clear();
        }
        if entries.is_empty() {
            self.set_catalog(ProviderCatalog {
                state: "ready".into(),
                ..Default::default()
            });
            return self.catalog();
        }
        {
            let mut catalog = self
                .inner
                .catalog
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            catalog.state = "starting".into();
            catalog.error = None;
        }
        match self.start_host(&entries, &signature, client).await {
            Ok((state, catalog)) => {
                *self
                    .inner
                    .host
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(state);
                self.set_catalog(catalog);
                // Accounts read from the sign-in file on start may renew
                // their tokens lazily on the first request; nothing else to do.
            }
            Err(err) => {
                self.set_catalog(ProviderCatalog {
                    state: "error".into(),
                    error: Some(err),
                    ..Default::default()
                });
            }
        }
        self.catalog()
    }

    fn set_catalog(&self, catalog: ProviderCatalog) {
        *self
            .inner
            .catalog
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = catalog;
    }

    async fn start_host(
        &self,
        entries: &[ProviderEntry],
        signature: &str,
        client: &reqwest::Client,
    ) -> Result<(HostState, ProviderCatalog), String> {
        let config_dir = &self.inner.config_dir;
        let node_bin = node::ensure_node(config_dir, client).await?;
        let host_dir = prepare_host_dir(config_dir)?;
        let models_dev_path = crate::models_dev::ensure_catalog(&host_dir)?;
        let manager_for_events = self.clone();
        let on_event = Arc::new(move |event: &Value| manager_for_events.handle_host_event(event));
        let host = ProviderHost::spawn(
            &node_bin,
            &host_dir.join("host.js"),
            &host_dir.join("node-shim.mjs"),
            &host_dir,
            Some(on_event),
        )?;
        let plugins: Vec<Value> = entries
            .iter()
            .map(|entry| {
                let mut item = json!({
                    "spec": entry.spec,
                    "target": entry.target.to_string_lossy(),
                    "path": true,
                });
                if let Some(options) = &entry.options {
                    if options.as_object().is_some_and(|map| !map.is_empty()) {
                        item["options"] = options.clone();
                    }
                }
                item
            })
            .collect();
        let mut chosen_options = self.prefs_snapshot().options;
        chosen_options
            .entry("workbuddy-ai".to_string())
            .or_insert_with(|| {
                HashMap::from([
                    ("free_only".to_string(), false),
                    ("hide_dsh".to_string(), true),
                    ("ai_flash_estimate".to_string(), false),
                ])
            });
        let params = json!({
            "authPath": host_dir.join("auth.json").to_string_lossy(),
            "modelsDevPath": models_dev_path.to_string_lossy(),
            "piPath": host_dir.join("pi.js").to_string_lossy(),
            "directory": host_dir.to_string_lossy(),
            "config": {},
            "prefer": {},
            "options": chosen_options,
            "plugins": plugins,
            "loadMillis": 20000,
            "listMillis": 20000,
            "lineMax": 32 * 1024 * 1024,
        });
        let init = match host
            .call("init", params, Duration::from_secs(180))
            .await
        {
            Ok(value) => value,
            Err(err) => {
                host.stop().await;
                return Err(format!("初始化供应商插件宿主失败：{err}"));
            }
        };
        let load_errors = parse_load_errors(&init);
        let list = match host.call("providers", json!({}), Duration::from_secs(120)).await {
            Ok(value) => value,
            Err(err) => {
                host.stop().await;
                return Err(format!("读取插件供应商失败：{err}"));
            }
        };
        let mut providers = parse_providers(&list);
        providers.retain(|provider| BUILTIN_PROVIDER_IDS.contains(&provider.id.as_str()));
        self.apply_preferences(&mut providers);
        // The catalog is the source of truth for the bridge; make sure a
        // provider the host listed twice keeps the first entry.
        let mut seen = std::collections::HashSet::new();
        providers.retain(|provider| !provider.id.is_empty() && seen.insert(provider.id.clone()));
        let catalog = ProviderCatalog {
            state: "ready".into(),
            error: None,
            runtime: Some(format!("Node {}", node::NODE_VERSION)),
            providers,
            load_errors,
        };
        Ok((
            HostState {
                host: Arc::new(host),
                signature: signature.to_string(),
            },
            catalog,
        ))
    }

    /// The running host, for the gateway bridge.
    pub async fn host(&self) -> Result<Arc<ProviderHost>, String> {
        let host = self
            .inner
            .host
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        match host {
            Some(state) if state.host.is_alive() => Ok(state.host),
            _ => Err("供应商插件宿主未就绪".to_string()),
        }
    }

    pub fn provider(&self, id: &str) -> Option<ProviderView> {
        self.catalog()
            .providers
            .into_iter()
            .find(|provider| provider.id == id)
    }

    /// Calls the host's `load` for one account: the loader's base URL,
    /// API key and headers.
    pub async fn load_account(&self, provider: &str, account: &str) -> Result<Value, String> {
        let host = self.host().await?;
        host.call(
            "load",
            json!({ "provider": provider, "account": account }),
            Duration::from_secs(30),
        )
        .await
    }

    async fn reload_list(&self, params: Value) -> Result<(), String> {
        let host = self.host().await?;
        let list = host
            .call("providers", params, Duration::from_secs(90))
            .await?;
        let mut providers = parse_providers(&list);
        providers.retain(|provider| BUILTIN_PROVIDER_IDS.contains(&provider.id.as_str()));
        self.apply_preferences(&mut providers);
        let mut catalog = self
            .inner
            .catalog
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        catalog.providers = providers;
        catalog.state = "ready".into();
        catalog.error = None;
        Ok(())
    }

    /// 重新向宿主读取全部供应商与模型（插件自行缓存列表时可带 refresh 强制刷新）。
    pub async fn refresh_providers(&self) -> ProviderCatalog {
        if let Err(err) = self.reload_list(json!({})).await {
            let mut catalog = self
                .inner
                .catalog
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            catalog.error = Some(err);
        }
        self.catalog()
    }

    /// 刷新单个供应商的模型列表。
    pub async fn refresh_provider(&self, provider: &str) -> ProviderCatalog {
        if let Err(err) = self
            .reload_list(json!({ "ask": [provider], "refresh": [provider] }))
            .await
        {
            let mut catalog = self
                .inner
                .catalog
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            catalog.error = Some(err);
        }
        self.catalog()
    }

    /// Saves the plugin-declared option switches of one provider.
    pub async fn set_provider_options(
        &self,
        provider_id: &str,
        values: &HashMap<String, bool>,
    ) -> Result<ProviderCatalog, String> {
        let provider = self
            .provider(provider_id)
            .ok_or_else(|| format!("未找到插件供应商：{provider_id}"))?;
        if provider.options.is_empty() {
            return Err(format!("{} 不支持插件选项", provider.name));
        }
        let mut next = self.prefs_snapshot();
        let entry = next.options.entry(provider_id.to_string()).or_default();
        for option in &provider.options {
            if let Some(value) = values.get(&option.key) {
                entry.insert(option.key.clone(), *value);
            }
        }
        let host = self.host().await?;
        host.call(
            "setProviderOptions",
            json!({ "options": &next.options }),
            Duration::from_secs(20),
        )
        .await?;
        self.reload_list(json!({ "ask": [provider_id] })).await?;
        self.commit_prefs(&next)?;
        self.refresh_catalog_preferences();
        Ok(self.catalog())
    }

    /// Saves which listed models of a provider AntX exposes to agents.
    pub fn set_provider_models(
        &self,
        provider_id: &str,
        models: Vec<String>,
    ) -> Result<ProviderCatalog, String> {
        let provider = self
            .provider(provider_id)
            .ok_or_else(|| format!("未找到插件供应商：{provider_id}"))?;
        let valid: std::collections::HashSet<&str> =
            provider.models.iter().map(|model| model.id.as_str()).collect();
        let mut selected = Vec::new();
        for id in models {
            if valid.contains(id.as_str()) && !selected.contains(&id) {
                selected.push(id);
            }
        }
        let mut next = self.prefs_snapshot();
        if selected.len() == valid.len() {
            // 全选即默认行为；不落盘具体列表，后续插件新增模型也能自动选中。
            next.models.remove(provider_id);
        } else {
            next.models.insert(provider_id.to_string(), selected);
        }
        self.commit_prefs(&next)?;
        self.refresh_catalog_preferences();
        Ok(self.catalog())
    }

    /// Saves or clears per-model overrides for one subscription provider model.
    pub fn set_model_settings(
        &self,
        provider_id: &str,
        model_id: &str,
        settings: Option<ProviderModelSettings>,
    ) -> Result<ProviderCatalog, String> {
        let provider = self
            .provider(provider_id)
            .ok_or_else(|| format!("未找到订阅供应商：{provider_id}"))?;
        if !provider.models.iter().any(|model| model.id == model_id) {
            return Err(format!("未找到模型：{model_id}"));
        }
        let mut next = self.prefs_snapshot();
        match settings {
            Some(settings) => {
                let settings = settings.normalized();
                settings.validate(model_id)?;
                next.model_settings
                    .entry(provider_id.to_string())
                    .or_default()
                    .insert(model_id.to_string(), settings);
            }
            None => {
                if let Some(models) = next.model_settings.get_mut(provider_id) {
                    models.remove(model_id);
                    if models.is_empty() {
                        next.model_settings.remove(provider_id);
                    }
                }
            }
        }
        self.commit_prefs(&next)?;
        self.refresh_catalog_preferences();
        Ok(self.catalog())
    }

    /// Turns the daily auto check-in switch of one provider on or off.
    pub fn set_provider_auto_checkin(
        &self,
        provider_id: &str,
        enabled: bool,
    ) -> Result<ProviderCatalog, String> {
        let provider = self
            .provider(provider_id)
            .ok_or_else(|| format!("未找到插件供应商：{provider_id}"))?;
        if enabled && !provider.checkin {
            return Err(format!("{} 不支持签到", provider.name));
        }
        let mut next = self.prefs_snapshot();
        if enabled {
            next.auto_checkin.insert(provider_id.to_string(), true);
        } else {
            next.auto_checkin.remove(provider_id);
        }
        self.commit_prefs(&next)?;
        self.refresh_catalog_preferences();
        Ok(self.catalog())
    }

    /// Reads one account's quota/usage from the plugin's `auth.usage` hook.
    pub async fn provider_usage(
        &self,
        provider_id: &str,
        account: &str,
    ) -> Result<Value, String> {
        let provider = self
            .provider(provider_id)
            .ok_or_else(|| format!("未找到插件供应商：{provider_id}"))?;
        if !provider.usage {
            return Err(format!("{} 不支持用量查询", provider.name));
        }
        if provider.accounts.is_empty() {
            return Err(format!("{} 尚未登录账号", provider.name));
        }
        let account_key = account.trim();
        let account_key = if account_key.is_empty() {
            provider.accounts[0].key.clone()
        } else {
            if !provider.accounts.iter().any(|item| item.key == account_key) {
                return Err("未找到插件账号".into());
            }
            account_key.to_string()
        };
        let host = self.host().await?;
        let mut value = match host
            .call(
                "usage",
                json!({ "provider": provider_id, "account": account_key }),
                Duration::from_secs(45),
            )
            .await
        {
            Ok(value) => value,
            Err(error) => {
                if sign_in_expired_text(&error) {
                    self.mark_account_lapsed(provider_id, &account_key, "usage", &error);
                }
                return Err(error);
            }
        };
        if !bool_of(&value, "notRead") {
            let said = str_of(&value, "signIn").to_ascii_lowercase();
            let error = str_of(&value, "error");
            match said.as_str() {
                "expired" => {
                    self.mark_account_lapsed(provider_id, &account_key, "usage", &error);
                }
                "renewed" => self.clear_account_lapsed(provider_id, &account_key),
                "kept" => {}
                _ if sign_in_expired_text(&error) => {
                    self.mark_account_lapsed(provider_id, &account_key, "usage", &error);
                }
                _ if error.trim().is_empty() => {
                    self.clear_account_lapsed(provider_id, &account_key);
                }
                _ => {}
            }
        }
        if self.is_account_lapsed(provider_id, &account_key) {
            if let Some(object) = value.as_object_mut() {
                object.insert("signIn".into(), json!("expired"));
            }
        }
        Ok(value)
    }

    /// Applies a `signIn` signal from the plugin host or a proxied response.
    pub fn record_sign_in(
        &self,
        provider_id: &str,
        account: &str,
        said: &str,
        source: &str,
        message: &str,
    ) {
        match said.trim().to_ascii_lowercase().as_str() {
            "expired" => self.mark_account_lapsed(provider_id, account, source, message),
            "renewed" => self.clear_account_lapsed(provider_id, account),
            _ => {}
        }
    }

    fn handle_host_event(&self, event: &Value) {
        if str_of(event, "event") != "signIn" {
            return;
        }
        let provider = str_of(event, "provider");
        let account = str_of(event, "account");
        if provider.trim().is_empty() || account.trim().is_empty() {
            return;
        }
        self.record_sign_in(&provider, &account, &str_of(event, "said"), "host", "");
    }

    fn canonical_account_key(&self, provider_id: &str, account: &str) -> String {
        let account = account.trim();
        if account.is_empty() {
            return self
                .provider(provider_id)
                .and_then(|provider| provider.accounts.first().map(|item| item.key.clone()))
                .unwrap_or_default();
        }
        if let Some(provider) = self.provider(provider_id) {
            if provider.accounts.iter().any(|item| item.key == account) {
                return account.to_string();
            }
            if let Some(found) = provider
                .accounts
                .iter()
                .find(|item| item.key.split('#').next() == Some(account))
            {
                return found.key.clone();
            }
        }
        account.to_string()
    }

    fn is_account_lapsed(&self, provider_id: &str, account: &str) -> bool {
        let account = self.canonical_account_key(provider_id, account);
        if account.is_empty() {
            return false;
        }
        let key = checkin_key(provider_id, &account);
        self.prefs_snapshot().lapsed.contains_key(&key)
    }

    fn mark_account_lapsed(
        &self,
        provider_id: &str,
        account: &str,
        source: &str,
        message: &str,
    ) {
        let account = self.canonical_account_key(provider_id, account);
        if account.is_empty() {
            return;
        }
        let key = checkin_key(provider_id, &account);
        let mut next = self.prefs_snapshot();
        if next.lapsed.contains_key(&key) {
            return;
        }
        next.lapsed.insert(
            key,
            ProviderAccountLapse {
                since: now_ms(),
                source: source.to_string(),
                message: message.trim().to_string(),
            },
        );
        if let Err(error) = self.commit_prefs(&next) {
            tracing::warn!(target: "antx_plugins::provider", "保存账号过期状态失败：{error}");
            return;
        }
        self.refresh_catalog_preferences();
    }

    fn clear_account_lapsed(&self, provider_id: &str, account: &str) {
        let account = self.canonical_account_key(provider_id, account);
        if account.is_empty() {
            return;
        }
        let key = checkin_key(provider_id, &account);
        let mut next = self.prefs_snapshot();
        if next.lapsed.remove(&key).is_none() {
            return;
        }
        if let Err(error) = self.commit_prefs(&next) {
            tracing::warn!(target: "antx_plugins::provider", "清除账号过期状态失败：{error}");
            return;
        }
        self.refresh_catalog_preferences();
    }

    /// Runs the plugin's `auth.checkin` hook for one account or all accounts.
    pub async fn provider_checkin(
        &self,
        provider_id: &str,
        account: Option<&str>,
    ) -> Result<ProviderCatalog, String> {
        let provider = self
            .provider(provider_id)
            .ok_or_else(|| format!("未找到插件供应商：{provider_id}"))?;
        if !provider.checkin {
            return Err(format!("{} 不支持签到", provider.name));
        }
        let today = beijing_day(now_ms());
        let accounts: Vec<String> = match account.map(str::trim).filter(|key| !key.is_empty()) {
            Some(key) => {
                if !provider.accounts.iter().any(|item| item.key == key) {
                    return Err("未找到插件账号".into());
                }
                vec![key.to_string()]
            }
            None => {
                if provider.accounts.is_empty() {
                    return Err(format!("{} 尚未登录账号", provider.name));
                }
                let prefs = self.prefs_snapshot();
                provider
                    .accounts
                    .iter()
                    .filter(|item| {
                        let key = checkin_key(provider_id, &item.key);
                        !prefs
                            .checkins
                            .get(&key)
                            .map(|record| {
                                record.day == today
                                    && (record.outcome == "claimed" || record.outcome == "done")
                            })
                            .unwrap_or(false)
                    })
                    .map(|item| item.key.clone())
                    .collect()
            }
        };
        if accounts.is_empty() {
            self.refresh_catalog_preferences();
            return Ok(self.catalog());
        }
        let host = self.host().await?;
        let mut records = Vec::new();
        for key in accounts {
            let result = host
                .call(
                    "checkin",
                    json!({ "provider": provider_id, "account": key }),
                    Duration::from_secs(60),
                )
                .await;
            let record = match result {
                Ok(value) => {
                    let outcome = str_of(&value, "outcome");
                    ProviderCheckinRecord {
                        provider: provider_id.to_string(),
                        account: key.clone(),
                        day: today.clone(),
                        outcome: if outcome.is_empty() {
                            "failed".into()
                        } else {
                            outcome
                        },
                        credit: value.get("credit").and_then(Value::as_f64).unwrap_or(0.0),
                        streak: value.get("streak").and_then(Value::as_i64).unwrap_or(0),
                        message: str_of(&value, "message"),
                        until: str_of(&value, "until"),
                        checked_at: now_ms(),
                    }
                }
                Err(err) => ProviderCheckinRecord {
                    provider: provider_id.to_string(),
                    account: key.clone(),
                    day: today.clone(),
                    outcome: "failed".into(),
                    credit: 0.0,
                    streak: 0,
                    message: err,
                    until: String::new(),
                    checked_at: now_ms(),
                },
            };
            records.push((key, record));
        }
        let mut next = self.prefs_snapshot();
        for (key, record) in records {
            next.checkins
                .insert(checkin_key(provider_id, &key), record);
        }
        self.commit_prefs(&next)?;
        self.refresh_catalog_preferences();
        Ok(self.catalog())
    }

    /// Runs the daily check-in for every provider with auto check-in enabled.
    pub async fn run_auto_checkins(&self) {
        let catalog = self.catalog();
        if catalog.state != "ready" {
            return;
        }
        let today = beijing_day(now_ms());
        for provider in catalog.providers {
            if !provider.checkin || !provider.signed_in || !provider.auto_checkin {
                continue;
            }
            for account in provider.accounts {
                let key = checkin_key(&provider.id, &account.key);
                let due = self
                    .prefs_snapshot()
                    .checkins
                    .get(&key)
                    .map(|record| {
                        record.day != today
                            || (record.outcome == "failed"
                                && now_ms().saturating_sub(record.checked_at) >= 30 * 60 * 1000)
                    })
                    .unwrap_or(true);
                if due {
                    let _ = self
                        .provider_checkin(&provider.id, Some(account.key.as_str()))
                        .await;
                }
            }
        }
    }

    /// The next question a sign-in method asks before starting.
    pub async fn signin_prompt(
        &self,
        provider: &str,
        method: usize,
        inputs: &Value,
    ) -> Result<Option<Value>, String> {
        let host = self.host().await?;
        let result = host
            .call(
                "prompt",
                json!({ "provider": provider, "method": method, "inputs": inputs }),
                Duration::from_secs(30),
            )
            .await?;
        Ok(result.get("prompt").cloned().filter(|value| !value.is_null()))
    }

    /// Checks one answer of the current prompt.
    pub async fn signin_validate(
        &self,
        provider: &str,
        method: usize,
        key: &str,
        value: &str,
    ) -> Result<Option<String>, String> {
        let host = self.host().await?;
        let result = host
            .call(
                "validate",
                json!({ "provider": provider, "method": method, "key": key, "value": value }),
                Duration::from_secs(15),
            )
            .await?;
        Ok(result
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_string))
    }

    /// Starts an OAuth sign-in (`authorize`).
    pub async fn signin_authorize(
        &self,
        provider: &str,
        method: usize,
        inputs: &Value,
        again: Option<&str>,
    ) -> Result<SignInAuthorizeView, String> {
        let host = self.host().await?;
        let mut params = json!({ "provider": provider, "method": method, "inputs": inputs });
        if let Some(again) = again.filter(|value| !value.is_empty()) {
            params["again"] = json!(again);
        }
        let result = host
            .call("authorize", params, Duration::from_secs(60))
            .await?;
        if !result.get("ok").and_then(Value::as_bool).unwrap_or(false) {
            let error = result
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("无法开始登录");
            return Err(error.to_string());
        }
        Ok(SignInAuthorizeView {
            session: result
                .get("session")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            flow: result
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("auto")
                .to_string(),
            url: result
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            instructions: result
                .get("instructions")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            opened: result.get("opened").and_then(Value::as_bool).unwrap_or(false),
            parallel: result
                .get("parallel")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }

    /// 在后台等待 OAuth 授权会话完成（浏览器回调或轮询），进度写入会话状态表。
    pub fn spawn_signin_wait(&self, session: String, provider: String) {
        let manager = self.clone();
        let wait_session = session.clone();
        tokio::spawn(async move {
            let result = manager.signin_callback(&wait_session, "").await;
            match result {
                Ok(()) => {
                    let _ = manager.reload_list(json!({ "ask": [provider] })).await;
                    manager.set_signin_status(SignInStatus {
                        session: wait_session,
                        status: "ok".into(),
                        error: None,
                    });
                }
                Err(err) => {
                    manager.set_signin_status(SignInStatus {
                        session: wait_session,
                        status: "error".into(),
                        error: Some(err),
                    });
                }
            }
        });
    }

    fn set_signin_status(&self, status: SignInStatus) {
        self.inner
            .signins
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(status.session.clone(), status);
    }

    pub fn signin_status(&self, session: &str) -> Option<SignInStatus> {
        self.inner
            .signins
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(session)
            .cloned()
    }

    /// Completes an OAuth sign-in with the code the user pasted.
    pub async fn signin_callback(&self, session: &str, code: &str) -> Result<(), String> {
        let host = self.host().await?;
        let result = host
            .call(
                "callback",
                json!({ "session": session, "code": code }),
                Duration::from_secs(300),
            )
            .await?;
        if !result.get("ok").and_then(Value::as_bool).unwrap_or(false) {
            let error = result
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("登录失败");
            return Err(error.to_string());
        }
        Ok(())
    }

    /// 用户关闭登录弹窗时取消挂起的 OAuth 会话。
    pub async fn signin_cancel(&self, session: &str) {
        if let Ok(host) = self.host().await {
            let _ = host
                .call(
                    "cancelAuthorization",
                    json!({ "session": session }),
                    Duration::from_secs(15),
                )
                .await;
        }
        let existing = self.signin_status(session);
        if existing.is_some() {
            self.set_signin_status(SignInStatus {
                session: session.to_string(),
                status: "cancelled".into(),
                error: None,
            });
        }
    }

    /// Completes an API-key sign-in.
    pub async fn signin_api_key(
        &self,
        provider: &str,
        method: usize,
        inputs: &Value,
        key: &str,
        again: Option<&str>,
    ) -> Result<(), String> {
        let host = self.host().await?;
        let mut params = json!({
            "provider": provider,
            "method": method,
            "inputs": inputs,
            "key": key,
        });
        if let Some(again) = again.filter(|value| !value.is_empty()) {
            params["again"] = json!(again);
        }
        let result = host
            .call("apiKey", params, Duration::from_secs(120))
            .await?;
        if !result.get("ok").and_then(Value::as_bool).unwrap_or(false) {
            let error = result
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("登录失败");
            return Err(error.to_string());
        }
        let _ = self.reload_list(json!({ "ask": [provider] })).await;
        Ok(())
    }

    /// Logs one account out by dropping it from the host's sign-in file,
    /// then reloads the host.
    pub async fn signout(&self, provider: &str, account_key: &str) -> Result<(), String> {
        let host_dir = self.inner.config_dir.join("plugins").join("provider-host");
        let auth_path = host_dir.join("auth.json");
        let raw = fs::read_to_string(&auth_path).unwrap_or_else(|_| "{}".to_string());
        let mut value: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
        let Some(map) = value.as_object_mut() else {
            return Err("读取登录凭据失败：文件格式无效".into());
        };
        let mut remove_base = false;
        if map.remove(account_key).is_none() {
            if let Some((base, index)) = account_key.rsplit_once('#') {
                if index.parse::<u32>().is_ok() {
                    map.remove(base);
                    remove_base = true;
                }
            }
        }
        write_auth_file(&auth_path, &value)?;
        let mut next = self.prefs_snapshot();
        let mut removed = next.lapsed.remove(&checkin_key(provider, account_key)).is_some();
        if remove_base {
            if let Some((base, _)) = account_key.rsplit_once('#') {
                removed |= next.lapsed.remove(&checkin_key(provider, base)).is_some();
            }
        }
        if removed {
            if let Err(error) = self.commit_prefs(&next) {
                tracing::warn!(target: "antx_plugins::provider", "清除账号过期状态失败：{error}");
            }
        }
        self.restart_after_auth_change().await;
        Ok(())
    }

    async fn restart_after_auth_change(&self) {
        let old = self
            .inner
            .host
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(old) = old {
            old.host.stop().await;
        }
        // The next management API call (or gateway request) sees the host
        // missing and starts it again with the same plugins.
    }

    /// 主动重启宿主并重新读取登录凭据。
    pub async fn restart(&self, store: &PluginStore, client: &reqwest::Client) -> ProviderCatalog {
        {
            let old = self
                .inner
                .host
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            if let Some(old) = old {
                old.host.stop().await;
            }
        }
        self.sync(store, client).await
    }
}

fn write_auth_file(path: &Path, value: &Value) -> Result<(), String> {
    let json = serde_json::to_string_pretty(value)
        .map_err(|err| format!("写入登录凭据失败：{err}"))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("写入登录凭据失败：{err}"))?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json.as_bytes()).map_err(|err| format!("写入登录凭据失败：{err}"))?;
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("写入登录凭据失败：{err}"));
    }
    Ok(())
}

fn write_if_stale(path: &Path, content: &str) -> Result<(), String> {
    let stale = fs::read(path)
        .map(|bytes| bytes != content.as_bytes())
        .unwrap_or(true);
    if stale {
        fs::write(path, content.as_bytes())
            .map_err(|err| format!("写入订阅供应商宿主文件失败：{err}"))?;
    }
    Ok(())
}

fn prepare_host_dir(config_dir: &Path) -> Result<PathBuf, String> {
    let dir = config_dir.join("plugins").join("provider-host");
    fs::create_dir_all(&dir).map_err(|err| format!("创建订阅供应商宿主目录失败：{err}"))?;
    for (name, content) in [
        ("host.js", HOST_JS),
        ("node-shim.mjs", NODE_SHIM_JS),
        ("pi.js", PI_JS),
    ] {
        write_if_stale(&dir.join(name), content)?;
    }
    for package in builtin_packages() {
        let target = dir.join("builtin").join(package.folder);
        fs::create_dir_all(&target)
            .map_err(|err| format!("创建内置订阅供应商目录失败：{err}"))?;
        for (relative, content) in package.files {
            let path = target.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|err| format!("创建内置订阅供应商目录失败：{err}"))?;
            }
            write_if_stale(&path, content)?;
        }
    }
    Ok(dir)
}

fn provider_entries(store: &PluginStore) -> Result<Vec<ProviderEntry>, String> {
    let host_dir = prepare_host_dir(store.config_dir())?;
    Ok(builtin_packages()
        .into_iter()
        .map(|package| ProviderEntry {
            spec: package.spec.to_string(),
            target: host_dir.join("builtin").join(package.folder),
            options: None,
        })
        .collect())
}

fn entries_signature(entries: &[ProviderEntry]) -> String {
    entries
        .iter()
        .map(|entry| {
            format!(
                "{}|{}|{}",
                entry.spec,
                entry.target.to_string_lossy(),
                entry
                    .options
                    .as_ref()
                    .map(Value::to_string)
                    .unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_load_errors(init: &Value) -> Vec<ProviderLoadError> {
    let mut out = Vec::new();
    if let Some(list) = init.get("plugins").and_then(Value::as_array) {
        for item in list {
            let error = item
                .get("error")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string);
            if let Some(error) = error {
                out.push(ProviderLoadError {
                    spec: item
                        .get("spec")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    error,
                });
            }
        }
    }
    out
}

fn localized_text(value: &Value, base_key: &str, lang_key: &str) -> String {
    if let Some(languages) = value.get(lang_key).and_then(Value::as_object) {
        for code in ["zh", "zh-CN", "zh-cn", "zh-Hans"] {
            if let Some(text) = languages.get(code).and_then(Value::as_str) {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
    }
    str_of(value, base_key)
}

fn load_prefs(path: &Path) -> ProviderPrefs {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_prefs(path: &Path, prefs: &ProviderPrefs) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("创建插件供应商配置目录失败：{err}"))?;
    }
    let raw = serde_json::to_vec_pretty(prefs)
        .map_err(|err| format!("序列化插件供应商配置失败：{err}"))?;
    fs::write(path, raw).map_err(|err| format!("保存插件供应商配置失败：{err}"))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn checkin_key(provider: &str, account: &str) -> String {
    format!("{provider}|{account}")
}

/// Beijing calendar day (`YYYY-MM-DD`) for a Unix millisecond timestamp.
fn beijing_day(timestamp_ms: u64) -> String {
    let seconds = (timestamp_ms / 1000) as i64 + 8 * 3600;
    let days = seconds.div_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

fn civil_from_days(days_since_epoch: i64) -> (i64, i64, i64) {
    // Howard Hinnant's civil_from_days.
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    (year + if month <= 2 { 1 } else { 0 }, month, day)
}

fn str_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn bool_of(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// Whether an error text means the account's sign-in has expired. Mirrors
/// Magpie's own fallback plus the wording used by the CodeArts adapter.
fn sign_in_expired_text(message: &str) -> bool {
    let text = message.trim().to_ascii_lowercase();
    if text.is_empty() {
        return false;
    }
    if text.contains("sign-in has expired")
        || text.contains("sign-in has lapsed")
        || text.contains("sign in again")
        || text.contains("security token has expired")
        || text.contains("token expired")
        || text.contains("token has expired")
        || text.contains("invalid_grant")
        || text.contains("登录已过期")
        || text.contains("登录过期")
        || text.contains("未登录")
        || text.contains("重新登录")
    {
        return true;
    }
    if let Some(index) = text.find("refresh token") {
        let tail = &text[index + "refresh token".len()..];
        let end = tail
            .find(|ch: char| matches!(ch, '.' | ';' | '\n'))
            .unwrap_or(tail.len());
        let segment = &tail[..end];
        if segment.contains("invalid") || segment.contains("revoked") || segment.contains("expired")
        {
            return true;
        }
    }
    false
}

fn u64_of(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn parse_providers(value: &Value) -> Vec<ProviderView> {
    let list = value
        .as_array()
        .cloned()
        .or_else(|| value.get("providers").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    list.iter().map(parse_provider).collect()
}

fn parse_provider(value: &Value) -> ProviderView {
    let id = str_of(value, "id");
    let default_npm = str_of(value, "npm");
    let methods = value
        .get("methods")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .enumerate()
                .map(|(index, item)| ProviderMethodView {
                    index,
                    kind: str_of(item, "type"),
                    label: str_of(item, "label"),
                    placeholder: str_of(item, "placeholder"),
                    keyless: bool_of(item, "keyless"),
                    key_asked: bool_of(item, "keyAsked"),
                })
                .collect()
        })
        .unwrap_or_default();
    let accounts: Vec<ProviderAccountView> = value
        .get("accounts")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    let key = str_of(item, "key");
                    let account_id = str_of(item, "accountId");
                    let plan = str_of(item, "plan");
                    let hint = str_of(item, "hint");
                    let label = [&hint, &account_id, &plan, &key]
                        .into_iter()
                        .find(|part| !part.trim().is_empty())
                        .cloned()
                        .unwrap_or_default();
                    ProviderAccountView {
                        key,
                        kind: str_of(item, "type"),
                        account_id,
                        plan,
                        hint,
                        label,
                        models: string_list(item.get("models")),
                        checkin_record: None,
                        lapsed: None,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let signed_in = bool_of(value, "signedIn") || !accounts.is_empty();
    // 未登录时宿主列出的 models 只是插件 config 里的内置默认清单，不是任何
    // 账号真实可用的模型；只有登录后才展示（以及进入路由）。
    let models = if signed_in {
        value
            .get("models")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .map(|item| {
                        let model_id = str_of(item, "id");
                        let api_id = {
                            let api = str_of(item, "apiId");
                            if api.trim().is_empty() {
                                model_id.clone()
                            } else {
                                api
                            }
                        };
                        let npm = {
                            let npm = str_of(item, "npm");
                            if npm.trim().is_empty() {
                                default_npm.clone()
                            } else {
                                npm
                            }
                        };
                        let name = {
                            let name = str_of(item, "name");
                            if name.trim().is_empty() {
                                model_id.clone()
                            } else {
                                name
                            }
                        };
                        let mut model = ProviderModelView {
                            id: model_id,
                            name,
                            npm,
                            url: str_of(item, "url"),
                            api_id,
                            context: u64_of(item, "context"),
                            output: u64_of(item, "output"),
                            reasoning: bool_of(item, "reasoning"),
                            image: bool_of(item, "image"),
                            inputs: string_list(item.get("inputs")),
                            variants: string_list(item.get("variants")),
                            selected: true,
                            free: bool_of(item, "free"),
                            rate: item.get("rate").and_then(Value::as_f64).unwrap_or(0.0),
                            tag: str_of(item, "tag"),
                            protocol: String::new(),
                        };
                        model.protocol = model_protocol(&model)
                            .map(|protocol| protocol.as_str().to_string())
                            .unwrap_or_default();
                        model
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let options = value
        .get("options")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let key = str_of(item, "key");
                    let label = localized_text(item, "label", "labels");
                    if key.is_empty() || label.is_empty() {
                        return None;
                    }
                    let default = bool_of(item, "default");
                    Some(ProviderOptionView {
                        key,
                        label,
                        description: localized_text(item, "description", "descriptions"),
                        default,
                        value: default,
                        confirm: localized_text(item, "confirm", "confirms"),
                        filters_models: bool_of(item, "filtersModels"),
                        placement: str_of(item, "placement"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let name = match id.as_str() {
        "codearts" => "华为云码".to_string(),
        "sensenova-token-plan" => "商汤日日新".to_string(),
        _ => str_of(value, "name"),
    };
    ProviderView {
        id,
        spec: str_of(value, "spec"),
        name,
        npm: default_npm,
        api: str_of(value, "api"),
        icon: str_of(value, "icon"),
        website: str_of(value, "website"),
        keys_url: str_of(value, "keysUrl"),
        signed_in,
        usage: bool_of(value, "usage"),
        checkin: bool_of(value, "checkin"),
        auto_checkin: false,
        options,
        methods,
        accounts,
        models,
        list_error: str_of(value, "listError"),
        model_settings: HashMap::new(),
    }
}

/// Whether a listed host fetch message is the end of the stream.
pub fn host_message_done(message: &HostMessage) -> bool {
    matches!(message, HostMessage::Done | HostMessage::Error(_))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(npm: &str, api_id: &str) -> ProviderModelView {
        ProviderModelView {
            id: "m".into(),
            api_id: api_id.into(),
            npm: npm.into(),
            ..Default::default()
        }
    }

    #[test]
    fn maps_magpie_protocols() {
        assert_eq!(
            model_protocol(&model("@ai-sdk/anthropic", "m")),
            Some(PluginProtocol::Anthropic)
        );
        assert_eq!(
            model_protocol(&model("@ai-sdk/google-vertex/anthropic", "m")),
            Some(PluginProtocol::Anthropic)
        );
        assert_eq!(
            model_protocol(&model("@ai-sdk/openai", "m")),
            Some(PluginProtocol::Responses)
        );
        assert_eq!(
            model_protocol(&model("@ai-sdk/openai-compatible", "m")),
            Some(PluginProtocol::Chat)
        );
        assert_eq!(model_protocol(&model("@ai-sdk/google", "m")), None);
        assert_eq!(
            model_protocol(&model("@ai-sdk/github-copilot", "gpt-5")),
            Some(PluginProtocol::Responses)
        );
        assert_eq!(
            model_protocol(&model("@ai-sdk/github-copilot", "gpt-5-mini")),
            Some(PluginProtocol::Chat)
        );
        assert_eq!(
            model_protocol(&model("@ai-sdk/github-copilot", "claude-sonnet-4")),
            Some(PluginProtocol::Chat)
        );
    }

    #[test]
    fn parses_provider_listing() {
        let value = json!([{
            "id": "demo",
            "spec": "demo-plugin@1.0.0",
            "name": "Demo",
            "npm": "@ai-sdk/anthropic",
            "api": "https://api.example.com/v1",
            "methods": [
                { "type": "oauth", "label": "Sign in" },
                { "type": "api", "label": "API key" }
            ],
            "accounts": [{ "key": "demo", "type": "api", "hint": "work", "models": ["m1"] }],
            "models": [{ "id": "m1", "name": "Model One", "apiId": "m1-api", "context": 1000, "reasoning": true }]
        }]);
        let providers = parse_providers(&value);
        assert_eq!(providers.len(), 1);
        let provider = &providers[0];
        assert_eq!(provider.id, "demo");
        assert_eq!(provider.methods.len(), 2);
        assert_eq!(provider.methods[1].index, 1);
        assert_eq!(provider.methods[1].kind, "api");
        assert_eq!(provider.accounts[0].label, "work");
        assert_eq!(provider.accounts[0].models, vec!["m1"]);
        let listed = &provider.models[0];
        assert_eq!(listed.name, "Model One");
        assert_eq!(listed.api_id, "m1-api");
        assert_eq!(listed.npm, "@ai-sdk/anthropic");
        assert_eq!(listed.protocol, "anthropic");
    }

    #[test]
    fn unsigned_provider_hides_bundled_models() {
        let value = json!([{
            "id": "demo",
            "spec": "demo-plugin@1.0.0",
            "name": "Demo",
            "npm": "@ai-sdk/openai-compatible",
            "api": "https://api.example.com/v1",
            "signedIn": false,
            "methods": [{ "type": "oauth", "label": "Sign in" }],
            "accounts": [],
            "models": [
                { "id": "m1", "name": "Bundled Model", "npm": "@ai-sdk/openai-compatible" },
                { "id": "m2", "name": "Another Bundled Model" }
            ]
        }]);
        let providers = parse_providers(&value);
        let provider = &providers[0];
        assert!(!provider.signed_in);
        assert!(provider.accounts.is_empty());
        assert!(provider.models.is_empty(), "unsigned provider must not list models: {:?}", provider.models);
    }

    #[test]
    fn supervisor_signature_changes_with_entries() {
        let entry = ProviderEntry {
            spec: "a@1".into(),
            target: PathBuf::from("/tmp/a"),
            options: None,
        };
        let first = entries_signature(std::slice::from_ref(&entry));
        let mut changed = entry.clone();
        changed.options = Some(json!({"k": true}));
        assert_ne!(first, entries_signature(&[changed]));
    }

    #[test]
    fn sign_in_expired_text_matches_magpie_and_codearts() {
        assert!(sign_in_expired_text(
            "CodeArts answered HTTP 400: API.0602 Bad request: the security token has expired"
        ));
        assert!(sign_in_expired_text("sign-in has lapsed; sign in again"));
        assert!(sign_in_expired_text("refresh token is invalid_grant"));
        assert!(sign_in_expired_text("登录已过期，请重新登录"));
        assert!(!sign_in_expired_text("usage limit reached"));
        assert!(!sign_in_expired_text(""));
    }

    #[test]
    fn account_lapse_persists_across_managers_and_clears() {
        let dir = tempfile::tempdir().unwrap();
        let manager = ProviderManager::new(dir.path().to_path_buf());
        let listing = json!([{
            "id": "codearts",
            "name": "CodeArts",
            "accounts": [{ "key": "codearts", "type": "oauth" }],
            "models": [{ "id": "m1" }]
        }]);
        manager.record_sign_in(
            "codearts",
            "codearts",
            "expired",
            "usage",
            "security token has expired",
        );
        let mut providers = parse_providers(&listing);
        manager.apply_preferences(&mut providers);
        let lapse = providers[0].accounts[0]
            .lapsed
            .as_ref()
            .expect("account should be marked lapsed");
        assert_eq!(lapse.source, "usage");
        assert!(lapse.message.contains("security token"));

        // A fresh manager (simulating restart) still sees the persisted lapse.
        let reloaded = ProviderManager::new(dir.path().to_path_buf());
        let mut providers = parse_providers(&listing);
        reloaded.apply_preferences(&mut providers);
        assert!(providers[0].accounts[0].lapsed.is_some());

        // `kept` leaves the mark; `renewed` clears it.
        reloaded.record_sign_in("codearts", "codearts", "kept", "host", "");
        let mut providers = parse_providers(&listing);
        reloaded.apply_preferences(&mut providers);
        assert!(providers[0].accounts[0].lapsed.is_some());
        reloaded.record_sign_in("codearts", "codearts", "renewed", "host", "");
        let mut providers = parse_providers(&listing);
        reloaded.apply_preferences(&mut providers);
        assert!(providers[0].accounts[0].lapsed.is_none());

        let after_restart = ProviderManager::new(dir.path().to_path_buf());
        let mut providers = parse_providers(&listing);
        after_restart.apply_preferences(&mut providers);
        assert!(providers[0].accounts[0].lapsed.is_none());
    }
}
