//! Installed provider plugins (`plugins.json`), the plugin market cache and
//! their management operations. Provider plugins run in Magpie's Bun host
//! through [`crate::provider::ProviderManager`].

use std::sync::RwLock;

use serde::Serialize;
use serde_json::{json, Value as JsonValue};

use crate::install::{prepare_install, PluginError};
use crate::market::{self, MarketSnapshot, MarketView};
use crate::package::inspect_provider_package;
use crate::store::{upsert_entry, PluginStore, SourceKind};

/// Upper bound for plugin options (1 MiB, same as Magpie).
pub const MAX_OPTIONS_BYTES: usize = 1024 * 1024;

/// What the management API shows for one installed provider plugin.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginView {
    pub spec: String,
    pub name: String,
    pub title: String,
    pub short_name: String,
    pub description: Option<String>,
    pub version: Option<String>,
    pub source: SourceKind,
    pub enabled: bool,
    pub added_at_ms: i64,
    pub options: JsonValue,
    pub options_example: Option<JsonValue>,
    pub error: Option<String>,
    /// Always `provider` (OpenCode provider/auth, Bun host); kept for API compatibility.
    pub kind: String,
}

/// One 「发现」 catalog row with its installed state.
#[derive(Debug, Clone, Default)]
struct MarketState {
    snapshot: Option<MarketSnapshot>,
    error: Option<String>,
}

pub struct PluginManager {
    store: PluginStore,
    op_lock: tokio::sync::Mutex<()>,
    market: RwLock<MarketState>,
    market_lock: tokio::sync::Mutex<()>,
    providers: crate::provider::ProviderManager,
}

impl PluginManager {
    pub fn new(config_dir: std::path::PathBuf) -> Self {
        let providers = crate::provider::ProviderManager::new(config_dir.clone());
        Self {
            store: PluginStore::new(config_dir),
            op_lock: tokio::sync::Mutex::new(()),
            market: RwLock::new(MarketState::default()),
            market_lock: tokio::sync::Mutex::new(()),
            providers,
        }
    }

    /// 「供应商接入」 plugins: Bun host, providers/models cache and sign-in flows.
    pub fn providers(&self) -> &crate::provider::ProviderManager {
        &self.providers
    }

    /// Starts a background (re)load of the provider-plugin host when the
    /// installed provider plugins changed.
    pub fn kick_providers(&self, client: &reqwest::Client) {
        self.providers.kick(&self.store, client);
    }

    pub fn store(&self) -> &PluginStore {
        &self.store
    }

    /// Creates plugin folders and loads the cached market snapshot.
    pub async fn init(&self) {
        if let Err(err) = self.store.ensure_dirs() {
            tracing::warn!(%err, "failed to prepare plugin directories");
        }
        if let Some(snapshot) = market::cached_market(&self.store) {
            self.market
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .snapshot = Some(snapshot);
        }
    }

    /// Snapshot of every installed provider plugin for the Plugins page.
    /// Legacy middleware or unsupported entries in `plugins.json` are ignored.
    pub fn list(&self) -> Result<Vec<PluginView>, String> {
        let entries = self.store.load()?;
        let market_items = self
            .market
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.items.clone())
            .unwrap_or_default();
        let mut views = Vec::new();
        for entry in entries {
            let target = self.store.target(&entry);
            let Ok(package) = inspect_provider_package(&target) else {
                continue;
            };
            let market_item = market_items.iter().find(|item| item.package == entry.name);
            let title = market_item
                .map(|item| item.name.clone())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| package.title.clone());
            let description = market_item
                .map(|item| item.summary.clone())
                .filter(|summary| !summary.trim().is_empty())
                .or_else(|| package.description.clone());
            let version = package.version.clone().or_else(|| entry.version.clone());
            views.push(PluginView {
                spec: entry.spec,
                name: entry.name.clone(),
                title,
                short_name: crate::package::short_name(&entry.name),
                description,
                version,
                source: entry.source,
                enabled: !entry.off,
                added_at_ms: entry.added_at_ms,
                options: entry
                    .options
                    .filter(JsonValue::is_object)
                    .unwrap_or_else(|| json!({})),
                options_example: package.options_example,
                error: None,
                kind: "provider".to_string(),
            });
        }
        Ok(views)
    }

    /// 「发现」 market: cached items, when they were fetched and the last
    /// refresh error (if any).
    pub fn market(&self) -> MarketView {
        let guard = self
            .market
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match &guard.snapshot {
            Some(snapshot) => MarketView {
                items: snapshot.items.clone(),
                updated_at_ms: Some(snapshot.updated_at_ms),
                error: guard.error.clone(),
            },
            None => MarketView {
                items: Vec::new(),
                updated_at_ms: None,
                error: guard.error.clone(),
            },
        }
    }

    /// Whether the cached market is missing or older than the refresh interval.
    pub fn market_needs_refresh(&self) -> bool {
        let guard = self
            .market
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match &guard.snapshot {
            Some(snapshot) => market::now_ms() - snapshot.updated_at_ms >= market::CACHE_TTL_MS,
            None => true,
        }
    }

    /// Fetches the Magpie market and usage stats again; keeps the previous
    /// items when the request fails and records the error for the page.
    pub async fn refresh_market(
        &self,
        client: &reqwest::Client,
    ) -> Result<MarketView, PluginError> {
        let _guard = self.market_lock.lock().await;
        match market::refresh(&self.store, client).await {
            Ok(snapshot) => {
                let view = MarketView {
                    items: snapshot.items.clone(),
                    updated_at_ms: Some(snapshot.updated_at_ms),
                    error: None,
                };
                let mut state = self
                    .market
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *state = MarketState {
                    snapshot: Some(snapshot),
                    error: None,
                };
                Ok(view)
            }
            Err(err) => {
                let mut state = self
                    .market
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                state.error = Some(err.to_string());
                Err(err)
            }
        }
    }

    fn view(&self, spec: &str) -> Option<PluginView> {
        self.list()
            .ok()?
            .into_iter()
            .find(|view| view.spec == spec)
    }

    /// Installs a 「供应商接入」 plugin and records it in `plugins.json`.
    pub async fn install(
        &self,
        client: &reqwest::Client,
        input: &str,
    ) -> Result<PluginView, PluginError> {
        let _guard = self.op_lock.lock().await;
        let entry = prepare_install(client, &self.store, input).await?;
        let mut list = self.store.load().map_err(PluginError::Io)?;
        upsert_entry(&mut list, entry.clone());
        self.store.save(&list).map_err(PluginError::Io)?;
        self.view(&entry.spec).ok_or_else(|| {
            PluginError::Io("插件已安装，但读取插件列表失败".into())
        })
    }

    /// Removes a plugin from `plugins.json` and deletes its installed files
    /// (local plugins stay where the user keeps them).
    pub async fn uninstall(&self, spec: &str) -> Result<(), PluginError> {
        let _guard = self.op_lock.lock().await;
        let mut list = self.store.load().map_err(PluginError::Io)?;
        let index = list
            .iter()
            .position(|entry| entry.spec == spec)
            .ok_or_else(|| PluginError::NotFound("未找到该插件".into()))?;
        let entry = list.remove(index);
        self.store.save(&list).map_err(PluginError::Io)?;
        if let Some(dir) = self.store.package_dir(&entry) {
            let packages = self.store.packages_dir();
            if dir.starts_with(&packages) && dir.exists() {
                if let Err(err) = std::fs::remove_dir_all(&dir) {
                    tracing::warn!(%err, path = %dir.display(), "failed to delete plugin directory");
                }
                // Scoped packages live under `packages/@scope/name`; drop the scope
                // folder once its last plugin is gone (remove_dir only succeeds when empty).
                if let Some(scope_dir) = dir.parent() {
                    if scope_dir != packages && scope_dir.starts_with(&packages) {
                        let _ = std::fs::remove_dir(scope_dir);
                    }
                }
            }
        }
        Ok(())
    }

    /// Turns a plugin on or off.
    pub async fn set_enabled(&self, spec: &str, enabled: bool) -> Result<PluginView, PluginError> {
        let _guard = self.op_lock.lock().await;
        let mut list = self.store.load().map_err(PluginError::Io)?;
        let entry = list
            .iter_mut()
            .find(|entry| entry.spec == spec)
            .ok_or_else(|| PluginError::NotFound("未找到该插件".into()))?;
        entry.off = !enabled;
        self.store.save(&list).map_err(PluginError::Io)?;
        self.view(spec)
            .ok_or_else(|| PluginError::Io("插件已更新，但读取插件列表失败".into()))
    }

    /// Replaces the plugin's `options` object passed to the provider host.
    pub async fn set_options(
        &self,
        spec: &str,
        options: Option<JsonValue>,
    ) -> Result<PluginView, PluginError> {
        if let Some(value) = &options {
            if !value.is_object() {
                return Err(PluginError::Invalid("插件选项必须是 JSON 对象".into()));
            }
            let size = serde_json::to_vec(value).map(|v| v.len()).unwrap_or(0);
            if size > MAX_OPTIONS_BYTES {
                return Err(PluginError::Invalid(format!(
                    "插件选项过大：{} 字节（上限 {} 字节）",
                    size, MAX_OPTIONS_BYTES
                )));
            }
        }
        let _guard = self.op_lock.lock().await;
        let mut list = self.store.load().map_err(PluginError::Io)?;
        let entry = list
            .iter_mut()
            .find(|entry| entry.spec == spec)
            .ok_or_else(|| PluginError::NotFound("未找到该插件".into()))?;
        entry.options = options;
        self.store.save(&list).map_err(PluginError::Io)?;
        self.view(spec)
            .ok_or_else(|| PluginError::Io("插件已更新，但读取插件列表失败".into()))
    }
}
