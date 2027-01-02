//! Built-in subscription provider adapters (WorkBuddy AI, WorkBuddy,
//! QwenWork, QwenWork Intl, CodeArts, Raccoon, SenseNova, ZCode, Muse) running
//! in the provider host under Node.
//!
//! [`ProviderManager`] owns one host process loaded with the built-in
//! adapters, caches the providers/models the host lists and drives the
//! sign-in flows (`prompt` / `validate` / `authorize` / `callback` /
//! `apiKey`).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::host::{HostMessage, ProviderHost};
use super::node;
use super::parse::*;
use super::views::*;

const HOST_JS: &str = include_str!("../../assets/provider-host/host.js");
const NODE_SHIM_JS: &str = include_str!("../../assets/provider-host/node-shim.mjs");
const PI_JS: &str = include_str!("../../assets/provider-host/pi.js");

fn plugin_protocol_label(protocol: PluginProtocol) -> &'static str {
    match protocol {
        PluginProtocol::Anthropic => "Anthropic",
        PluginProtocol::Responses => "Responses",
        PluginProtocol::Chat => "OpenAI Chat",
    }
}

/// Mirrors `RESERVED_EXTRA_BODY_KEYS` in `agentx-config`.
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

const ZCODE_SPEC: &str = "@magpie-community/opencode-zcode-auth";
const ZCODE_FILES: &[(&str, &str)] = &[
    (
        "index.mjs",
        include_str!("../../assets/providers/opencode-zcode-auth/index.mjs"),
    ),
    (
        "opencode.mjs",
        include_str!("../../assets/providers/opencode-zcode-auth/opencode.mjs"),
    ),
    (
        "opencode2.mjs",
        include_str!("../../assets/providers/opencode-zcode-auth/opencode2.mjs"),
    ),
    (
        "prompt.mjs",
        include_str!("../../assets/providers/opencode-zcode-auth/prompt.mjs"),
    ),
    (
        "package.json",
        include_str!("../../assets/providers/opencode-zcode-auth/package.json"),
    ),
];

const MUSE_SPEC: &str = "@agentx/opencode-muse-auth";
const MUSE_FILES: &[(&str, &str)] = &[
    (
        "index.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/index.mjs"),
    ),
    (
        "opencode.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/opencode.mjs"),
    ),
    (
        "package.json",
        include_str!("../../assets/providers/opencode-muse-auth/package.json"),
    ),
    (
        "engine/browser.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/browser.mjs"),
    ),
    (
        "engine/cdp.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/cdp.mjs"),
    ),
    (
        "engine/login.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/login.mjs"),
    ),
    (
        "engine/macos-app.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/macos-app.mjs"),
    ),
    (
        "engine/main.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/main.mjs"),
    ),
    (
        "engine/media.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/media.mjs"),
    ),
    (
        "engine/muse.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/muse.mjs"),
    ),
    (
        "engine/net.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/net.mjs"),
    ),
    (
        "engine/parent.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/parent.mjs"),
    ),
    (
        "engine/paths.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/paths.mjs"),
    ),
    (
        "engine/prompt.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/prompt.mjs"),
    ),
    (
        "engine/prompts-media.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/prompts-media.mjs"),
    ),
    (
        "engine/server.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/server.mjs"),
    ),
    (
        "engine/store.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/store.mjs"),
    ),
    (
        "engine/tools.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/tools.mjs"),
    ),
    (
        "engine/version.mjs",
        include_str!("../../assets/providers/opencode-muse-auth/engine/version.mjs"),
    ),
];

/// Subscription providers available in AgentX.
const BUILTIN_PROVIDER_IDS: [&str; 9] = [
    "workbuddy-ai",
    "workbuddy",
    "qwenwork",
    "qwenwork-intl",
    "codearts",
    "raccoon",
    "sensenova-token-plan",
    "zcode",
    "muse",
];

struct BuiltinPackage {
    spec: &'static str,
    folder: &'static str,
    files: &'static [(&'static str, &'static str)],
}

fn builtin_packages() -> [BuiltinPackage; 7] {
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
        BuiltinPackage {
            spec: ZCODE_SPEC,
            folder: "opencode-zcode-auth",
            files: ZCODE_FILES,
        },
        BuiltinPackage {
            spec: MUSE_SPEC,
            folder: "opencode-muse-auth",
            files: MUSE_FILES,
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ProviderPrefs {
    #[serde(default)]
    options: HashMap<String, HashMap<String, bool>>,
    /// Provider id → exposed model ids; absent means no model selected.
    #[serde(default)]
    models: HashMap<String, Vec<String>>,
    /// Provider id → model ids added manually on top of the plugin's own catalog.
    #[serde(default)]
    extra_models: HashMap<String, Vec<String>>,
    /// Whether legacy implicit "all models selected" defaults were migrated.
    #[serde(default)]
    selection_migrated: bool,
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
    /// Provider ids explicitly disabled in the providers list and routing.
    #[serde(default)]
    disabled: Vec<String>,
    /// Preferred display order for plugin providers.
    #[serde(default)]
    order: Vec<String>,
    /// Provider id → custom upstream request headers.
    #[serde(default)]
    headers: HashMap<String, HashMap<String, String>>,
    /// Provider id → extra JSON fields merged into upstream request bodies.
    #[serde(default)]
    extra_body: HashMap<String, HashMap<String, Value>>,
    /// Provider id → fixed client User-Agent identity.
    #[serde(default)]
    client_identity: HashMap<String, agentx_core::ClientIdentity>,
}

#[derive(Clone)]
struct HostState {
    host: Arc<ProviderHost>,
    signature: String,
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
        let had_prefs_file = prefs_path.exists();
        let mut prefs = load_prefs(&prefs_path);
        let catalog = load_catalog_cache(&config_dir);
        if !prefs.selection_migrated {
            if !catalog.providers.is_empty() {
                for provider in &catalog.providers {
                    if !prefs.models.contains_key(&provider.id) {
                        prefs.models.insert(
                            provider.id.clone(),
                            provider.models.iter().map(|model| model.id.clone()).collect(),
                        );
                    }
                }
                prefs.selection_migrated = true;
                if let Err(err) = save_prefs(&prefs_path, &prefs) {
                    tracing::warn!(target: "agentx_plugins::provider", "迁移订阅供应商模型选择失败：{err}");
                }
            } else if !had_prefs_file {
                prefs.selection_migrated = true;
            }
        }
        let manager = Self {
            inner: Arc::new(ProviderInner {
                config_dir,
                prefs_path,
                prefs: StdMutex::new(prefs),
                host: StdMutex::new(None),
                catalog: RwLock::new(catalog),
                signins: StdMutex::new(HashMap::new()),
                sync_lock: tokio::sync::Mutex::new(()),
                syncing: AtomicBool::new(false),
            }),
        };
        if !manager.catalog().providers.is_empty() {
            manager.refresh_catalog_preferences();
        }
        manager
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
        let mut prefs = self.prefs_snapshot();
        if !prefs.selection_migrated {
            // 老版本未保存过勾选时默认全选；首次升级时保留现有选择，
            // 此后新登录的供应商默认不勾选任何模型。
            for provider in providers.iter() {
                if !prefs.models.contains_key(&provider.id) {
                    prefs.models.insert(
                        provider.id.clone(),
                        provider.models.iter().map(|model| model.id.clone()).collect(),
                    );
                }
            }
            prefs.selection_migrated = true;
            if let Err(err) = self.commit_prefs(&prefs) {
                tracing::warn!(target: "agentx_plugins::provider", "保存模型选择迁移结果失败：{err}");
            }
        }
        let today = beijing_day(crate::now_ms() as u64);
        if !prefs.order.is_empty() {
            let rank: HashMap<&str, usize> = prefs
                .order
                .iter()
                .enumerate()
                .map(|(index, id)| (id.as_str(), index))
                .collect();
            providers.sort_by_key(|provider| {
                rank.get(provider.id.as_str())
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        }
        for provider in providers {
            if let Some(values) = prefs.options.get(&provider.id) {
                for option in &mut provider.options {
                    if let Some(value) = values.get(&option.key) {
                        option.value = *value;
                    }
                }
            }
            provider.enabled = !prefs.disabled.iter().any(|id| id == &provider.id);
            let previous_extras: std::collections::HashSet<String> =
                provider.extra_models.iter().cloned().collect();
            if !previous_extras.is_empty() {
                provider
                    .models
                    .retain(|model| !previous_extras.contains(&model.id));
            }
            let host_ids: std::collections::HashSet<String> =
                provider.models.iter().map(|model| model.id.clone()).collect();
            let mut extras = Vec::new();
            for raw in prefs.extra_models.get(&provider.id).into_iter().flatten() {
                let id = raw.trim();
                if id.is_empty() || host_ids.contains(id) || extras.iter().any(|item: &String| item == id) {
                    continue;
                }
                extras.push(id.to_string());
            }
            for id in &extras {
                if provider.models.iter().any(|model| model.id == *id) {
                    continue;
                }
                let mut model = ProviderModelView {
                    id: id.clone(),
                    name: id.clone(),
                    npm: provider.npm.clone(),
                    url: provider.api.clone(),
                    api_id: id.clone(),
                    inputs: vec!["text".to_string()],
                    ..Default::default()
                };
                model.protocol = model_protocol(&model)
                    .map(|protocol| protocol.as_str().to_string())
                    .unwrap_or_default();
                provider.models.push(model);
            }
            provider.extra_models = extras;
            if let Some(selected) = prefs.models.get(&provider.id) {
                for model in &mut provider.models {
                    model.selected = selected.iter().any(|id| id == &model.id);
                }
            } else {
                for model in &mut provider.models {
                    model.selected = false;
                }
            }
            provider.auto_checkin = prefs
                .auto_checkin
                .get(&provider.id)
                .copied()
                .unwrap_or(false);
            provider.model_settings = prefs
                .model_settings
                .get(&provider.id)
                .cloned()
                .unwrap_or_default();
            provider.headers = prefs
                .headers
                .get(&provider.id)
                .cloned()
                .unwrap_or_default();
            provider.extra_body = prefs
                .extra_body
                .get(&provider.id)
                .cloned()
                .unwrap_or_default();
            provider.client_identity = prefs
                .client_identity
                .get(&provider.id)
                .copied()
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

    /// Runs `f` against the current catalog without cloning it first. Keep the
    /// closure short: the catalog read lock is held for its duration.
    pub fn with_catalog<R>(&self, f: impl FnOnce(&ProviderCatalog) -> R) -> R {
        let catalog = self
            .inner
            .catalog
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&catalog)
    }

    /// Whether the running host matches the provider plugins currently
    /// installed and enabled.
    pub fn is_current(&self, config_dir: &Path) -> bool {
        let Ok(entries) = provider_entries(config_dir) else {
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
            None => entries.is_empty() && self.catalog().state == "ready",
        }
    }

    /// Starts a background sync when the built-in provider host is not
    /// running or its files changed. Safe to call from request handlers.
    pub fn kick(&self, config_dir: &Path, client: &reqwest::Client) {
        if self.is_current(config_dir) {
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
            catalog.error = None;
            if catalog.state == "ready" && !catalog.providers.is_empty() {
                // Serve the cached catalog immediately and let the host warm up behind it.
                catalog.refreshing = true;
            } else {
                catalog.state = "starting".into();
                catalog.refreshing = false;
            }
        }
        let manager = self.clone();
        let config_dir = config_dir.to_path_buf();
        let client = client.clone();
        tokio::spawn(async move {
            manager.sync(&config_dir, &client).await;
            manager.inner.syncing.store(false, Ordering::SeqCst);
        });
    }

    /// (Re)loads the host with the built-in subscription provider adapters.
    ///
    /// When a cached catalog exists on disk, only the Node host is started
    /// (about one second); the cached providers and models stay visible instead
    /// of waiting for slow vendor model listings on every launch.
    pub async fn sync(&self, config_dir: &Path, client: &reqwest::Client) -> ProviderCatalog {
        self.sync_inner(config_dir, client, false).await
    }

    async fn sync_inner(
        &self,
        config_dir: &Path,
        client: &reqwest::Client,
        force_list: bool,
    ) -> ProviderCatalog {
        let _guard = self.inner.sync_lock.lock().await;
        let entries = match provider_entries(config_dir) {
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
                    let mut catalog = self
                        .inner
                        .catalog
                        .write()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    catalog.refreshing = false;
                    drop(catalog);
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
                runtime: Some(format!("Node {}", node::NODE_VERSION)),
                ..Default::default()
            });
            self.save_catalog_cache();
            return self.catalog();
        }
        let keep_cached = {
            let mut catalog = self
                .inner
                .catalog
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            catalog.error = None;
            if catalog.state == "ready" && !catalog.providers.is_empty() {
                catalog.refreshing = true;
                true
            } else {
                catalog.state = "starting".into();
                catalog.refreshing = false;
                false
            }
        };
        match self.spawn_host(&entries, &signature, client).await {
            Ok((state, load_errors)) => {
                let host = state.host.clone();
                *self
                    .inner
                    .host
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(state);
                let runtime = Some(format!("Node {}", node::NODE_VERSION));
                // A cached launch only starts the host: model listings can wait
                // for slow vendor endpoints and are refreshed explicitly.
                if keep_cached && !force_list {
                    let mut catalog = self.catalog();
                    catalog.state = "ready".into();
                    catalog.error = None;
                    catalog.refreshing = false;
                    catalog.runtime = runtime;
                    catalog.load_errors = load_errors;
                    self.set_catalog(catalog);
                    self.save_catalog_cache();
                    return self.catalog();
                }
                match self.list_provider_views(&host).await {
                    Ok(providers) => {
                        self.set_catalog(ProviderCatalog {
                            state: "ready".into(),
                            error: None,
                            runtime,
                            providers,
                            load_errors,
                            refreshing: false,
                        });
                        self.save_catalog_cache();
                    }
                    Err(err) => {
                        let old = self
                            .inner
                            .host
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .take();
                        if let Some(old) = old {
                            old.host.stop().await;
                        }
                        self.set_catalog(ProviderCatalog {
                            state: "error".into(),
                            error: Some(err),
                            ..Default::default()
                        });
                    }
                }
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

    fn save_catalog_cache(&self) {
        let catalog = self.catalog();
        if catalog.state != "ready" {
            return;
        }
        let cache = CatalogCache {
            signature: builtin_signature(&self.inner.config_dir),
            runtime: catalog.runtime.clone(),
            providers: catalog.providers,
        };
        let path = cache_path(&self.inner.config_dir);
        if let Some(parent) = path.parent() {
            if let Err(err) = fs::create_dir_all(parent) {
                tracing::warn!(target: "agentx_plugins::provider", "创建订阅供应商缓存目录失败：{err}");
                return;
            }
        }
        let raw = match serde_json::to_vec(&cache) {
            Ok(raw) => raw,
            Err(err) => {
                tracing::warn!(target: "agentx_plugins::provider", "序列化订阅供应商缓存失败：{err}");
                return;
            }
        };
        if let Err(err) = fs::write(&path, raw) {
            tracing::warn!(target: "agentx_plugins::provider", "写入订阅供应商缓存失败：{err}");
        }
    }

    async fn spawn_host(
        &self,
        entries: &[ProviderEntry],
        signature: &str,
        client: &reqwest::Client,
    ) -> Result<(HostState, Vec<ProviderLoadError>), String> {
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
        let init = match host.call("init", params, Duration::from_secs(180)).await {
            Ok(value) => value,
            Err(err) => {
                host.stop().await;
                return Err(format!("初始化供应商插件宿主失败：{err}"));
            }
        };
        let load_errors = parse_load_errors(&init);
        Ok((
            HostState {
                host: Arc::new(host),
                signature: signature.to_string(),
            },
            load_errors,
        ))
    }

    async fn list_provider_views(&self, host: &ProviderHost) -> Result<Vec<ProviderView>, String> {
        let list = host
            .call("providers", json!({}), Duration::from_secs(120))
            .await
            .map_err(|err| format!("读取插件供应商失败：{err}"))?;
        let mut providers = parse_providers(&list);
        providers.retain(|provider| BUILTIN_PROVIDER_IDS.contains(&provider.id.as_str()));
        self.apply_preferences(&mut providers);
        // The catalog is the source of truth for the bridge; make sure a
        // provider the host listed twice keeps the first entry.
        let mut seen = std::collections::HashSet::new();
        providers.retain(|provider| !provider.id.is_empty() && seen.insert(provider.id.clone()));
        Ok(providers)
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
        self.with_catalog(|catalog| {
            catalog
                .providers
                .iter()
                .find(|provider| provider.id == id)
                .cloned()
        })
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
        let mut seen = std::collections::HashSet::new();
        providers.retain(|provider| !provider.id.is_empty() && seen.insert(provider.id.clone()));
        let mut catalog = self
            .inner
            .catalog
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        catalog.providers = providers;
        catalog.state = "ready".into();
        catalog.error = None;
        catalog.refreshing = false;
        drop(catalog);
        self.save_catalog_cache();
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

    /// Saves which models of a provider AgentX exposes to agents. `extra_models`
    /// carries manually added ids that are merged into the plugin catalog.
    pub fn set_provider_models(
        &self,
        provider_id: &str,
        models: Vec<String>,
        extra_models: Vec<String>,
    ) -> Result<ProviderCatalog, String> {
        let provider = self
            .provider(provider_id)
            .ok_or_else(|| format!("未找到插件供应商：{provider_id}"))?;
        let previous_extras: std::collections::HashSet<&str> = provider
            .extra_models
            .iter()
            .map(String::as_str)
            .collect();
        let host_ids: std::collections::HashSet<&str> = provider
            .models
            .iter()
            .filter(|model| !previous_extras.contains(model.id.as_str()))
            .map(|model| model.id.as_str())
            .collect();
        let mut extras = Vec::new();
        for raw in extra_models {
            let id = raw.trim();
            if id.is_empty()
                || id.len() > 200
                || host_ids.contains(id)
                || extras.iter().any(|item: &String| item == id)
            {
                continue;
            }
            extras.push(id.to_string());
        }
        let valid: std::collections::HashSet<&str> = host_ids
            .iter()
            .copied()
            .chain(extras.iter().map(String::as_str))
            .collect();
        let mut selected = Vec::new();
        for raw in models {
            let id = raw.trim().to_string();
            if valid.contains(id.as_str()) && !selected.contains(&id) {
                selected.push(id);
            }
        }
        let mut next = self.prefs_snapshot();
        next.selection_migrated = true;
        next.models.insert(provider_id.to_string(), selected);
        if extras.is_empty() {
            next.extra_models.remove(provider_id);
        } else {
            next.extra_models.insert(provider_id.to_string(), extras);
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
                if let Some(protocol) = settings.protocol {
                    let supported = provider
                        .models
                        .iter()
                        .any(|model| model.protocol == protocol.as_str());
                    if !supported {
                        return Err(format!(
                            "{} 的模型目录没有 {} 协议，无法固定 {} 的请求协议",
                            provider.name,
                            plugin_protocol_label(protocol),
                            model_id
                        ));
                    }
                }
                for alias in &settings.aliases {
                    if provider
                        .models
                        .iter()
                        .any(|model| model.id == *alias || model.api_id == *alias)
                    {
                        return Err(format!("模型映射别名「{alias}」与已有模型冲突"));
                    }
                    for (other_id, other) in &provider.model_settings {
                        if other_id != model_id && other.aliases.iter().any(|item| item == alias) {
                            return Err(format!(
                                "模型映射别名「{alias}」已被模型 {other_id} 使用"
                            ));
                        }
                    }
                }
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

    /// Enables or disables exposing one subscription provider to agents.
    pub fn set_provider_enabled(
        &self,
        provider_id: &str,
        enabled: bool,
    ) -> Result<ProviderCatalog, String> {
        if self.provider(provider_id).is_none() {
            return Err(format!("未找到订阅供应商：{provider_id}"));
        }
        let mut next = self.prefs_snapshot();
        if enabled {
            next.disabled.retain(|id| id != provider_id);
        } else if !next.disabled.iter().any(|id| id == provider_id) {
            next.disabled.push(provider_id.to_string());
        }
        self.commit_prefs(&next)?;
        self.refresh_catalog_preferences();
        Ok(self.catalog())
    }

    /// Persists the display order of subscription providers. Missing providers
    /// keep their existing relative order after the supplied ids.
    pub fn set_provider_order(&self, ids: Vec<String>) -> Result<ProviderCatalog, String> {
        let catalog = self.catalog();
        let known: std::collections::HashSet<&str> = catalog
            .providers
            .iter()
            .map(|provider| provider.id.as_str())
            .collect();
        let mut order = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for raw in ids {
            let id = raw.trim().to_string();
            if id.is_empty() {
                continue;
            }
            if !known.contains(id.as_str()) {
                return Err(format!("未找到订阅供应商：{id}"));
            }
            if !seen.insert(id.clone()) {
                return Err(format!("订阅供应商「{id}」在排序列表中重复"));
            }
            order.push(id);
        }
        for provider in &catalog.providers {
            if !seen.contains(&provider.id) {
                order.push(provider.id.clone());
            }
        }
        let mut next = self.prefs_snapshot();
        next.order = order;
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

    /// Saves provider-level advanced request settings for one subscription provider.
    pub fn set_provider_advanced(
        &self,
        provider_id: &str,
        headers: HashMap<String, String>,
        extra_body: HashMap<String, Value>,
        client_identity: agentx_core::ClientIdentity,
    ) -> Result<ProviderCatalog, String> {
        if self.provider(provider_id).is_none() {
            return Err(format!("未找到插件供应商：{provider_id}"));
        }
        let headers = clean_advanced_headers(headers)?;
        let extra_body = clean_advanced_extra_body(extra_body)?;
        let mut next = self.prefs_snapshot();
        if headers.is_empty() {
            next.headers.remove(provider_id);
        } else {
            next.headers.insert(provider_id.to_string(), headers);
        }
        if extra_body.is_empty() {
            next.extra_body.remove(provider_id);
        } else {
            next.extra_body.insert(provider_id.to_string(), extra_body);
        }
        if client_identity == agentx_core::ClientIdentity::Passthrough {
            next.client_identity.remove(provider_id);
        } else {
            next.client_identity
                .insert(provider_id.to_string(), client_identity);
        }
        self.commit_prefs(&next)?;
        self.refresh_catalog_preferences();
        Ok(self.catalog())
    }

    /// Reads one account's quota/usage from the plugin's `auth.usage` hook.
    pub async fn provider_usage(&self, provider_id: &str, account: &str) -> Result<Value, String> {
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

    fn mark_account_lapsed(&self, provider_id: &str, account: &str, source: &str, message: &str) {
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
                since: crate::now_ms() as u64,
                source: source.to_string(),
                message: message.trim().to_string(),
            },
        );
        if let Err(error) = self.commit_prefs(&next) {
            tracing::warn!(target: "agentx_plugins::provider", "保存账号过期状态失败：{error}");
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
            tracing::warn!(target: "agentx_plugins::provider", "清除账号过期状态失败：{error}");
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
        let today = beijing_day(crate::now_ms() as u64);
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
                        checked_at: crate::now_ms() as u64,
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
                    checked_at: crate::now_ms() as u64,
                },
            };
            records.push((key, record));
        }
        let mut next = self.prefs_snapshot();
        for (key, record) in records {
            next.checkins.insert(checkin_key(provider_id, &key), record);
        }
        self.commit_prefs(&next)?;
        self.refresh_catalog_preferences();
        Ok(self.catalog())
    }

    /// Runs one of the plugin's card actions (e.g. opening the vendor's page
    /// where the user finishes a claim) for one account.
    pub async fn provider_action(
        &self,
        provider_id: &str,
        account: &str,
        action_id: &str,
    ) -> Result<Value, String> {
        let provider = self
            .provider(provider_id)
            .ok_or_else(|| format!("未找到插件供应商：{provider_id}"))?;
        if provider.accounts.is_empty() {
            return Err(format!("{} 尚未登录账号", provider.name));
        }
        let account_key = account.trim();
        let account_key = if account_key.is_empty() {
            provider.accounts[0].key.clone()
        } else if provider.accounts.iter().any(|item| item.key == account_key) {
            account_key.to_string()
        } else {
            return Err("未找到插件账号".into());
        };
        if action_id.trim().is_empty() {
            return Err("缺少操作 ID".into());
        }
        let host = self.host().await?;
        host.call(
            "action",
            json!({ "provider": provider_id, "account": account_key, "id": action_id.trim() }),
            Duration::from_secs(45),
        )
        .await
    }

    /// Runs the daily check-in for every provider with auto check-in enabled.
    /// Returns false while the catalog or host is not ready, so the caller can
    /// retry shortly instead of skipping a whole interval.
    pub async fn run_auto_checkins(&self) -> bool {
        let catalog = self.catalog();
        if catalog.state != "ready" {
            return false;
        }
        if let Err(err) = self.host().await {
            tracing::debug!(target: "agentx_plugins::provider", "自动签到等待宿主就绪：{err}");
            return false;
        }
        let today = beijing_day(crate::now_ms() as u64);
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
                                && (crate::now_ms() as u64).saturating_sub(record.checked_at)
                                    >= 30 * 60 * 1000)
                    })
                    .unwrap_or(true);
                if due {
                    let _ = self
                        .provider_checkin(&provider.id, Some(account.key.as_str()))
                        .await;
                }
            }
        }
        true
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
        Ok(result
            .get("prompt")
            .cloned()
            .filter(|value| !value.is_null()))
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
            opened: result
                .get("opened")
                .and_then(Value::as_bool)
                .unwrap_or(false),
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
                // 浏览器登录需等待用户在授权页完成操作（Muse 最长 20 分钟），超时过短会被误判失败。
                Duration::from_secs(20 * 60),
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
        let mut removed_keys = Vec::new();
        if map.remove(account_key).is_some() {
            removed_keys.push(account_key.to_string());
        } else if let Some((base, index)) = account_key.rsplit_once('#') {
            if index.parse::<u32>().is_ok() && map.remove(base).is_some() {
                removed_keys.push(base.to_string());
                remove_base = true;
            }
        }
        write_auth_file(&auth_path, &value)?;
        self.remove_signed_out_account(provider, &removed_keys);
        let mut next = self.prefs_snapshot();
        let mut removed = next
            .lapsed
            .remove(&checkin_key(provider, account_key))
            .is_some();
        if remove_base {
            if let Some((base, _)) = account_key.rsplit_once('#') {
                removed |= next.lapsed.remove(&checkin_key(provider, base)).is_some();
            }
        }
        if removed {
            if let Err(error) = self.commit_prefs(&next) {
                tracing::warn!(target: "agentx_plugins::provider", "清除账号过期状态失败：{error}");
            }
        }
        self.restart_after_auth_change().await;
        Ok(())
    }

    fn remove_signed_out_account(&self, provider: &str, removed_keys: &[String]) {
        if removed_keys.is_empty() {
            return;
        }
        let mut catalog = self
            .inner
            .catalog
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut changed = false;
        if let Some(view) = catalog
            .providers
            .iter_mut()
            .find(|item| item.id == provider)
        {
            let before = view.accounts.len();
            view.accounts
                .retain(|account| !removed_keys.iter().any(|key| key == &account.key));
            if view.accounts.len() != before {
                changed = true;
                if view.accounts.is_empty() {
                    view.signed_in = false;
                    view.models.clear();
                    view.list_error.clear();
                }
            }
        }
        drop(catalog);
        if changed {
            self.save_catalog_cache();
        }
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
    pub async fn restart(&self, config_dir: &Path, client: &reqwest::Client) -> ProviderCatalog {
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
        self.sync_inner(config_dir, client, true).await
    }
}

fn write_auth_file(path: &Path, value: &Value) -> Result<(), String> {
    let json =
        serde_json::to_string_pretty(value).map_err(|err| format!("写入登录凭据失败：{err}"))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("写入登录凭据失败：{err}"))?;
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
        fs::create_dir_all(&target).map_err(|err| format!("创建内置订阅供应商目录失败：{err}"))?;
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

fn provider_entries(config_dir: &Path) -> Result<Vec<ProviderEntry>, String> {
    let host_dir = prepare_host_dir(config_dir)?;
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

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct CatalogCache {
    #[serde(default)]
    signature: String,
    #[serde(default)]
    runtime: Option<String>,
    #[serde(default)]
    providers: Vec<ProviderView>,
}

fn cache_path(config_dir: &Path) -> PathBuf {
    config_dir
        .join("plugins")
        .join("provider-catalog-cache.json")
}

fn digest_packages(packages: &[BuiltinPackage]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;

    let mut hasher = Sha256::new();
    for package in packages {
        hasher.update(package.spec.as_bytes());
        hasher.update([0]);
        for (relative, content) in package.files {
            hasher.update(relative.as_bytes());
            hasher.update([0]);
            hasher.update(content.as_bytes());
            hasher.update([0]);
        }
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn builtin_signature(config_dir: &Path) -> String {
    let host_dir = config_dir.join("plugins").join("provider-host");
    let packages = builtin_packages();
    let entries: Vec<ProviderEntry> = packages
        .iter()
        .map(|package| ProviderEntry {
            spec: package.spec.to_string(),
            target: host_dir.join("builtin").join(package.folder),
            options: None,
        })
        .collect();
    // 内置插件代码或资源变化时让供应商目录缓存失效，避免升级后仍显示旧登录方式与旧模型。
    format!("{}\ncontent:{}", entries_signature(&entries), digest_packages(&packages))
}

fn load_catalog_cache(config_dir: &Path) -> ProviderCatalog {
    let raw = match fs::read_to_string(cache_path(config_dir)) {
        Ok(raw) => raw,
        Err(_) => {
            return ProviderCatalog {
                state: "unloaded".into(),
                ..Default::default()
            };
        }
    };
    let cache: CatalogCache = match serde_json::from_str(&raw) {
        Ok(cache) => cache,
        Err(err) => {
            tracing::warn!(target: "agentx_plugins::provider", "忽略损坏的订阅供应商缓存：{err}");
            return ProviderCatalog {
                state: "unloaded".into(),
                ..Default::default()
            };
        }
    };
    if cache.signature != builtin_signature(config_dir) || cache.providers.is_empty() {
        return ProviderCatalog {
            state: "unloaded".into(),
            ..Default::default()
        };
    }
    ProviderCatalog {
        state: "ready".into(),
        error: None,
        runtime: cache
            .runtime
            .or_else(|| Some(format!("Node {}", node::NODE_VERSION))),
        providers: cache.providers,
        load_errors: Vec::new(),
        refreshing: false,
    }
}

fn clean_advanced_headers(
    headers: HashMap<String, String>,
) -> Result<HashMap<String, String>, String> {
    let mut out = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for (raw_name, raw_value) in headers {
        let name = raw_name.trim().to_string();
        let value = raw_value.trim().to_string();
        if name.is_empty() {
            continue;
        }
        if !is_valid_header_name(&name) {
            return Err(format!("请求头名称「{name}」格式无效"));
        }
        if !is_valid_header_value(&value) {
            return Err(format!("请求头「{name}」的值包含不支持的字符"));
        }
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(format!("请求头「{name}」重复"));
        }
        out.insert(name, value);
    }
    Ok(out)
}

fn clean_advanced_extra_body(
    extra: HashMap<String, Value>,
) -> Result<HashMap<String, Value>, String> {
    let mut out = HashMap::new();
    for (raw_key, value) in extra {
        let forced = raw_key.starts_with('!');
        let key = raw_key.strip_prefix('!').unwrap_or(&raw_key).trim();
        if key.is_empty() {
            return Err("额外请求体字段名不能为空".to_string());
        }
        if RESERVED_EXTRA_BODY_KEYS
            .iter()
            .any(|reserved| reserved.eq_ignore_ascii_case(key))
        {
            return Err(format!("额外请求体不能包含受控字段「{key}」"));
        }
        out.insert(
            if forced {
                format!("!{key}")
            } else {
                key.to_string()
            },
            value,
        );
    }
    Ok(out)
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
        assert!(
            provider.models.is_empty(),
            "unsigned provider must not list models: {:?}",
            provider.models
        );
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
    fn builtin_content_digest_changes_when_adapter_code_changes() {
        let first = [BuiltinPackage {
            spec: "@agentx/test",
            folder: "test",
            files: &[("index.mjs", "label: old")],
        }];
        let changed = [BuiltinPackage {
            spec: "@agentx/test",
            folder: "test",
            files: &[("index.mjs", "label: new")],
        }];
        assert_ne!(digest_packages(&first), digest_packages(&changed));
        assert_eq!(digest_packages(&first), digest_packages(&first));
    }

    #[test]
    fn catalog_cache_restores_ready_catalog_on_restart() {
        let dir = tempfile::tempdir().unwrap();
        let manager = ProviderManager::new(dir.path().to_path_buf());
        let listing = json!([{
            "id": "workbuddy-ai",
            "name": "WorkBuddy AI",
            "signedIn": true,
            "accounts": [{ "key": "workbuddy-ai", "type": "oauth" }],
            "models": [{ "id": "hy-image-3.5", "name": "HY-Image-3.5" }]
        }]);
        let providers = parse_providers(&listing);
        manager.set_catalog(ProviderCatalog {
            state: "ready".into(),
            runtime: Some("Node test".into()),
            providers,
            ..Default::default()
        });
        manager.save_catalog_cache();
        assert!(cache_path(dir.path()).exists());

        let reloaded = ProviderManager::new(dir.path().to_path_buf());
        let catalog = reloaded.catalog();
        assert_eq!(catalog.state, "ready");
        assert_eq!(catalog.providers.len(), 1);
        assert_eq!(catalog.providers[0].id, "workbuddy-ai");
        assert_eq!(catalog.providers[0].models[0].id, "hy-image-3.5");
        assert!(!catalog.refreshing);
    }

    #[test]
    fn new_provider_defaults_to_no_selected_models() {
        let dir = tempfile::tempdir().unwrap();
        let manager = ProviderManager::new(dir.path().to_path_buf());
        let listing = json!([{
            "id": "workbuddy-ai",
            "name": "WorkBuddy AI",
            "signedIn": true,
            "accounts": [{ "key": "workbuddy-ai", "type": "oauth" }],
            "models": [{ "id": "m1" }, { "id": "m2" }]
        }]);
        let mut providers = parse_providers(&listing);
        manager.apply_preferences(&mut providers);
        assert!(providers[0].models.iter().all(|model| !model.selected));
        manager.set_catalog(ProviderCatalog {
            state: "ready".into(),
            providers,
            ..Default::default()
        });

        let updated = manager
            .set_provider_models(
                "workbuddy-ai",
                vec!["m1".into(), "m2".into()],
                Vec::new(),
            )
            .unwrap();
        assert!(updated.providers[0].models.iter().all(|model| model.selected));

        let reloaded = ProviderManager::new(dir.path().to_path_buf());
        let mut restored = parse_providers(&json!([{
            "id": "workbuddy-ai",
            "name": "WorkBuddy AI",
            "signedIn": true,
            "accounts": [{ "key": "workbuddy-ai", "type": "oauth" }],
            "models": [{ "id": "m1" }, { "id": "m2" }, { "id": "m3" }]
        }]));
        reloaded.apply_preferences(&mut restored);
        assert!(restored[0].models[0].selected);
        assert!(restored[0].models[1].selected);
        assert!(!restored[0].models[2].selected);
    }

    #[test]
    fn manual_model_ids_are_merged_and_persisted_for_plugin_providers() {
        let dir = tempfile::tempdir().unwrap();
        let manager = ProviderManager::new(dir.path().to_path_buf());
        let listing = json!([{
            "id": "workbuddy-ai",
            "name": "WorkBuddy AI",
            "signedIn": true,
            "npm": "@ai-sdk/openai-compatible",
            "api": "https://example.test/v1",
            "accounts": [{ "key": "workbuddy-ai", "type": "oauth" }],
            "models": [{ "id": "m1" }]
        }]);
        manager.set_catalog(ProviderCatalog {
            state: "ready".into(),
            providers: parse_providers(&listing),
            ..Default::default()
        });
        let updated = manager
            .set_provider_models(
                "workbuddy-ai",
                vec!["m1".into(), "custom-id".into()],
                vec!["custom-id".into(), " custom-id ".into()],
            )
            .unwrap();
        let provider = &updated.providers[0];
        assert_eq!(provider.extra_models, vec!["custom-id"]);
        let extra = provider
            .models
            .iter()
            .find(|model| model.id == "custom-id")
            .expect("extra model merged");
        assert!(extra.selected);
        assert_eq!(extra.protocol, "chat");
        assert!(provider
            .models
            .iter()
            .find(|model| model.id == "m1")
            .is_some_and(|model| model.selected));

        let reloaded = ProviderManager::new(dir.path().to_path_buf());
        let mut restored = parse_providers(&listing);
        reloaded.apply_preferences(&mut restored);
        assert_eq!(restored[0].extra_models, vec!["custom-id"]);
        assert!(restored[0]
            .models
            .iter()
            .any(|model| model.id == "custom-id" && model.selected));
        // 重复应用偏好不会叠加出重复的自定义模型。
        reloaded.apply_preferences(&mut restored);
        assert_eq!(
            restored[0]
                .models
                .iter()
                .filter(|model| model.id == "custom-id")
                .count(),
            1
        );
    }

    #[test]
    fn model_protocol_and_client_identity_overrides_validate_and_persist() {
        let dir = tempfile::tempdir().unwrap();
        let manager = ProviderManager::new(dir.path().to_path_buf());
        let listing = json!([{
            "id": "workbuddy-ai",
            "name": "WorkBuddy AI",
            "signedIn": true,
            "npm": "@ai-sdk/openai-compatible",
            "api": "https://example.test/v2",
            "accounts": [{ "key": "workbuddy-ai", "type": "oauth" }],
            "models": [
                { "id": "chat-model", "npm": "@ai-sdk/openai-compatible", "apiId": "chat-model", "url": "https://example.test/v2" },
                { "id": "claude-model", "npm": "@ai-sdk/anthropic", "apiId": "claude-model", "url": "https://example.test/v1" }
            ]
        }]);
        manager.set_catalog(ProviderCatalog {
            state: "ready".into(),
            providers: parse_providers(&listing),
            ..Default::default()
        });
        let updated = manager
            .set_model_settings(
                "workbuddy-ai",
                "chat-model",
                Some(ProviderModelSettings {
                    protocol: Some(PluginProtocol::Anthropic),
                    client_identity: Some(agentx_core::ClientIdentity::ClaudeCode),
                    aliases: vec!["chat-alias".into(), " chat-alias ".into()],
                    ..Default::default()
                }),
            )
            .unwrap();
        let settings = updated.providers[0]
            .model_settings
            .get("chat-model")
            .expect("saved model settings");
        assert_eq!(settings.protocol, Some(PluginProtocol::Anthropic));
        assert_eq!(
            settings.client_identity,
            Some(agentx_core::ClientIdentity::ClaudeCode)
        );
        assert_eq!(settings.aliases, vec!["chat-alias"]);

        let duplicate_alias = manager
            .set_model_settings(
                "workbuddy-ai",
                "claude-model",
                Some(ProviderModelSettings {
                    aliases: vec!["chat-alias".into()],
                    ..Default::default()
                }),
            )
            .unwrap_err();
        assert!(duplicate_alias.contains("已被模型 chat-model 使用"), "{duplicate_alias}");
        let model_conflict = manager
            .set_model_settings(
                "workbuddy-ai",
                "chat-model",
                Some(ProviderModelSettings {
                    aliases: vec!["claude-model".into()],
                    ..Default::default()
                }),
            )
            .unwrap_err();
        assert!(model_conflict.contains("与已有模型冲突"), "{model_conflict}");

        let error = manager
            .set_model_settings(
                "workbuddy-ai",
                "chat-model",
                Some(ProviderModelSettings {
                    protocol: Some(PluginProtocol::Responses),
                    ..Default::default()
                }),
            )
            .unwrap_err();
        assert!(error.contains("没有 Responses 协议"), "{error}");

        let reloaded = ProviderManager::new(dir.path().to_path_buf());
        let mut restored = parse_providers(&listing);
        reloaded.apply_preferences(&mut restored);
        let settings = restored[0]
            .model_settings
            .get("chat-model")
            .expect("restored model settings");
        assert_eq!(settings.protocol, Some(PluginProtocol::Anthropic));
        assert_eq!(
            settings.client_identity,
            Some(agentx_core::ClientIdentity::ClaudeCode)
        );
    }

    #[test]
    fn legacy_implicit_all_selection_is_migrated_once() {
        let dir = tempfile::tempdir().unwrap();
        let prefs_path = dir.path().join("plugins").join("provider-prefs.json");
        fs::create_dir_all(prefs_path.parent().unwrap()).unwrap();
        fs::write(&prefs_path, b"{}").unwrap();
        let listing = json!([{
            "id": "workbuddy-ai",
            "name": "WorkBuddy AI",
            "signedIn": true,
            "accounts": [{ "key": "workbuddy-ai", "type": "oauth" }],
            "models": [{ "id": "m1" }, { "id": "m2" }]
        }]);
        let cache = CatalogCache {
            signature: builtin_signature(dir.path()),
            runtime: None,
            providers: parse_providers(&listing),
        };
        fs::write(cache_path(dir.path()), serde_json::to_vec(&cache).unwrap()).unwrap();

        let manager = ProviderManager::new(dir.path().to_path_buf());
        let catalog = manager.catalog();
        assert!(catalog.providers[0].models.iter().all(|model| model.selected));
        let prefs: ProviderPrefs =
            serde_json::from_str(&fs::read_to_string(&prefs_path).unwrap()).unwrap();
        assert!(prefs.selection_migrated);
        assert_eq!(prefs.models["workbuddy-ai"], vec!["m1", "m2"]);

        let mut fresh = parse_providers(&json!([{
            "id": "new-provider",
            "name": "New",
            "signedIn": true,
            "accounts": [{ "key": "new-provider", "type": "oauth" }],
            "models": [{ "id": "n1" }]
        }]));
        manager.apply_preferences(&mut fresh);
        assert!(!fresh[0].models[0].selected);
    }

    #[tokio::test]
    async fn signout_updates_catalog_and_cache_without_listing_providers() {
        let dir = tempfile::tempdir().unwrap();
        let host_dir = dir.path().join("plugins").join("provider-host");
        fs::create_dir_all(&host_dir).unwrap();
        fs::write(
            host_dir.join("auth.json"),
            serde_json::to_vec(&json!({
                "workbuddy-ai": { "type": "oauth", "access": "one" },
                "workbuddy-ai#alt": { "type": "oauth", "access": "two" }
            }))
            .unwrap(),
        )
        .unwrap();
        let manager = ProviderManager::new(dir.path().to_path_buf());
        let listing = json!([{
            "id": "workbuddy-ai",
            "name": "WorkBuddy AI",
            "signedIn": true,
            "accounts": [
                { "key": "workbuddy-ai", "type": "oauth" },
                { "key": "workbuddy-ai#alt", "type": "oauth" }
            ],
            "models": [{ "id": "m1" }]
        }]);
        manager.set_catalog(ProviderCatalog {
            state: "ready".into(),
            providers: parse_providers(&listing),
            ..Default::default()
        });

        manager.signout("workbuddy-ai", "workbuddy-ai").await.unwrap();
        let catalog = manager.catalog();
        assert!(catalog.providers[0].signed_in);
        assert_eq!(catalog.providers[0].accounts.len(), 1);
        assert_eq!(catalog.providers[0].accounts[0].key, "workbuddy-ai#alt");
        assert_eq!(catalog.providers[0].models.len(), 1);
        let reloaded = ProviderManager::new(dir.path().to_path_buf());
        assert_eq!(reloaded.catalog().providers[0].accounts.len(), 1);

        manager.signout("workbuddy-ai", "workbuddy-ai#alt").await.unwrap();
        let catalog = manager.catalog();
        assert!(!catalog.providers[0].signed_in);
        assert!(catalog.providers[0].accounts.is_empty());
        assert!(catalog.providers[0].models.is_empty());
        let auth: Value = serde_json::from_slice(&fs::read(host_dir.join("auth.json")).unwrap()).unwrap();
        assert!(auth.as_object().unwrap().is_empty());
    }

    #[test]
    fn builtin_packages_include_zcode_adapter() {
        assert!(BUILTIN_PROVIDER_IDS.contains(&"zcode"));
        let packages = builtin_packages();
        let zcode = packages
            .iter()
            .find(|package| package.spec == ZCODE_SPEC)
            .expect("zcode adapter package");
        assert!(zcode.files.iter().any(|(name, _)| *name == "index.mjs"));
        assert!(zcode.files.iter().any(|(name, _)| *name == "prompt.mjs"));
    }

    #[test]
    fn builtin_packages_include_muse_adapter() {
        assert!(BUILTIN_PROVIDER_IDS.contains(&"muse"));
        let packages = builtin_packages();
        let muse = packages
            .iter()
            .find(|package| package.spec == MUSE_SPEC)
            .expect("muse adapter package");
        assert!(muse.files.iter().any(|(name, _)| *name == "index.mjs"));
        assert!(muse.files.iter().any(|(name, _)| *name == "opencode.mjs"));
        assert!(muse.files.iter().any(|(name, _)| *name == "package.json"));
        assert!(muse.files.iter().any(|(name, _)| *name == "engine/main.mjs"));
        assert!(muse.files.iter().any(|(name, _)| *name == "engine/media.mjs"));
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

    #[test]
    fn provider_advanced_settings_apply_persist_and_validate() {
        let dir = tempfile::tempdir().unwrap();
        let manager = ProviderManager::new(dir.path().to_path_buf());
        let listing = json!([{
            "id": "demo",
            "name": "Demo",
            "signedIn": true,
            "accounts": [{ "key": "demo", "type": "oauth" }]
        }]);
        let seed = |manager: &ProviderManager| {
            manager.set_catalog(ProviderCatalog {
                state: "ready".into(),
                providers: parse_providers(&listing),
                ..Default::default()
            });
        };
        seed(&manager);
        let catalog = manager
            .set_provider_advanced(
                "demo",
                HashMap::from([("X-Trace".into(), " on ".into())]),
                HashMap::from([("service_tier".into(), json!("flex"))]),
                agentx_core::ClientIdentity::ZCode,
            )
            .unwrap();
        let provider = &catalog.providers[0];
        assert_eq!(
            provider.headers.get("X-Trace").map(String::as_str),
            Some("on")
        );
        assert_eq!(provider.extra_body.get("service_tier"), Some(&json!("flex")));
        assert_eq!(provider.client_identity, agentx_core::ClientIdentity::ZCode);

        // A fresh manager reads the same values from provider-prefs.json.
        let reloaded = ProviderManager::new(dir.path().to_path_buf());
        let mut providers = parse_providers(&listing);
        reloaded.apply_preferences(&mut providers);
        assert_eq!(
            providers[0].headers.get("X-Trace").map(String::as_str),
            Some("on")
        );
        assert_eq!(
            providers[0].extra_body.get("service_tier"),
            Some(&json!("flex"))
        );
        assert_eq!(providers[0].client_identity, agentx_core::ClientIdentity::ZCode);

        seed(&reloaded);
        let err = reloaded
            .set_provider_advanced(
                "demo",
                HashMap::from([("Bad Header".into(), "x".into())]),
                HashMap::new(),
                agentx_core::ClientIdentity::Passthrough,
            )
            .unwrap_err();
        assert!(err.contains("请求头名称"));
        let err = reloaded
            .set_provider_advanced(
                "demo",
                HashMap::new(),
                HashMap::from([("model".into(), json!("other"))]),
                agentx_core::ClientIdentity::Passthrough,
            )
            .unwrap_err();
        assert!(err.contains("受控字段"));

        // Clearing everything removes the saved overrides.
        let cleared = reloaded
            .set_provider_advanced(
                "demo",
                HashMap::new(),
                HashMap::new(),
                agentx_core::ClientIdentity::Passthrough,
            )
            .unwrap();
        assert!(cleared.providers[0].headers.is_empty());
        assert!(cleared.providers[0].extra_body.is_empty());
        assert_eq!(
            cleared.providers[0].client_identity,
            agentx_core::ClientIdentity::Passthrough
        );
    }

    #[test]
    fn disabled_and_order_preferences_apply_and_persist() {
        let dir = tempfile::tempdir().unwrap();
        let manager = ProviderManager::new(dir.path().to_path_buf());
        let listing = json!([
            { "id": "alpha", "name": "Alpha", "signedIn": true, "accounts": [{ "key": "a", "type": "oauth" }] },
            { "id": "beta", "name": "Beta", "signedIn": true, "accounts": [{ "key": "b", "type": "oauth" }] }
        ]);
        {
            let mut prefs = manager.inner.prefs.lock().unwrap();
            prefs.disabled.push("alpha".into());
            prefs.order = vec!["beta".into(), "alpha".into()];
        }
        let mut providers = parse_providers(&listing);
        manager.apply_preferences(&mut providers);
        assert_eq!(providers[0].id, "beta");
        assert!(providers[0].enabled);
        assert_eq!(providers[1].id, "alpha");
        assert!(!providers[1].enabled);

        let mut saved = manager.prefs_snapshot();
        saved.order = vec!["beta".into(), "alpha".into()];
        manager.commit_prefs(&saved).unwrap();
        let reloaded = ProviderManager::new(dir.path().to_path_buf());
        let mut providers = parse_providers(&listing);
        reloaded.apply_preferences(&mut providers);
        assert_eq!(providers[0].id, "beta");
        assert!(!providers[1].enabled);
    }
}
