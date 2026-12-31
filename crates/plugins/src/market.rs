//! Magpie community plugin market: `registry.json` plus public usage stats.
//!
//! The list is read from magpie-community/plugins and the usage numbers from
//! Magpie's public stats endpoint; both are merged into a snapshot that is
//! cached at `plugins/market.json` so the Plugins page opens without waiting
//! on the network and keeps showing the last list while offline.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::header::{ACCEPT, USER_AGENT};
use serde::{Deserialize, Serialize};

use crate::install::PluginError;
use crate::store::PluginStore;

pub const REGISTRY_URL: &str =
    "https://raw.githubusercontent.com/magpie-community/plugins/main/registry.json";
pub const STATS_URL: &str = "https://usemagpie.ai/api/plugins/stats";

/// Upper bound for either remote JSON body.
const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
const CACHE_FILE: &str = "market.json";

/// How long a cached market snapshot stays fresh before the app refreshes it.
pub const CACHE_TTL_MS: i64 = 60 * 60 * 1000;

/// One plugin shown under 「发现 · Magpie 插件市场」.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketItem {
    pub package: String,
    pub name: String,
    /// `middleware`, `provider`, `agent`, `page`, `tools` or `other`.
    pub kind: String,
    pub summary: String,
    /// Whether AntX can install and run this plugin. The market only exposes
    /// 「供应商接入」 (provider) plugins now, so visible items are always `true`.
    #[serde(default)]
    pub supported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Computers that used the plugin in the last seven days (Magpie stats).
    #[serde(default)]
    pub users: u64,
    /// Magpie users who liked the plugin.
    #[serde(default)]
    pub likes: u64,
    #[serde(default)]
    pub community: bool,
}

/// The cached market list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketSnapshot {
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub items: Vec<MarketItem>,
}

/// What the management API returns for the market: cached items, when they
/// were fetched, and the last refresh error (shown while older items stay up).
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketView {
    pub items: Vec<MarketItem>,
    pub updated_at_ms: Option<i64>,
    pub error: Option<String>,
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn cache_path(store: &PluginStore) -> PathBuf {
    store.plugins_dir().join(CACHE_FILE)
}

/// Reads the last saved snapshot; `None` when missing or unreadable.
pub fn load_cache(store: &PluginStore) -> Option<MarketSnapshot> {
    let raw = fs::read_to_string(cache_path(store)).ok()?;
    let snapshot: MarketSnapshot = serde_json::from_str(&raw).ok()?;
    if snapshot.items.is_empty() {
        return None;
    }
    Some(snapshot)
}

/// Whether AntX can install and run this kind of plugin: only provider sign-in
/// (`provider`, OpenCode auth plugins). Magpie-only kinds (middleware, agent,
/// page, tools) are left out of the market.
pub fn is_supported_kind(kind: &str) -> bool {
    matches!(kind, "provider")
}

pub fn cached_market(store: &PluginStore) -> Option<MarketSnapshot> {
    let snapshot = load_cache(store)?;
    let items: Vec<MarketItem> = snapshot
        .items
        .into_iter()
        .filter(|item| is_supported_kind(&item.kind))
        .map(|mut item| {
            item.supported = true;
            item
        })
        .collect();
    if items.is_empty() {
        return None;
    }
    Some(MarketSnapshot {
        updated_at_ms: snapshot.updated_at_ms,
        items,
    })
}

fn save_cache(store: &PluginStore, snapshot: &MarketSnapshot) -> Result<(), String> {
    fs::create_dir_all(store.plugins_dir())
        .map_err(|err| format!("创建插件市场缓存目录失败：{err}"))?;
    let mut json = serde_json::to_string_pretty(snapshot)
        .map_err(|err| format!("序列化插件市场缓存失败：{err}"))?;
    json.push('\n');
    let path = cache_path(store);
    let tmp = store
        .plugins_dir()
        .join(format!(".market.json.tmp-{}", std::process::id()));
    fs::write(&tmp, json.as_bytes()).map_err(|err| format!("写入插件市场缓存失败：{err}"))?;
    if let Err(err) = fs::rename(&tmp, &path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("保存插件市场缓存失败：{err}"));
    }
    Ok(())
}

async fn get_json_bytes(
    client: &reqwest::Client,
    url: &str,
    what: &str,
    timeout: Duration,
) -> Result<Vec<u8>, PluginError> {
    let response = client
        .get(url)
        .header(USER_AGENT, format!("antx/{}", env!("CARGO_PKG_VERSION")))
        .header(ACCEPT, "application/json")
        .timeout(timeout)
        .send()
        .await
        .map_err(|err| PluginError::Network(format!("{what}失败：{err}")))?;
    let status = response.status();
    if !status.is_success() {
        return Err(PluginError::Network(format!("{what}失败：HTTP {status}")));
    }
    if let Some(len) = response.content_length() {
        if len as usize > MAX_BODY_BYTES {
            return Err(PluginError::Network(format!(
                "{what}失败：响应过大（上限 {} MiB）",
                MAX_BODY_BYTES / 1024 / 1024
            )));
        }
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|err| PluginError::Network(format!("{what}失败：{err}")))?;
    if bytes.len() > MAX_BODY_BYTES {
        return Err(PluginError::Network(format!(
            "{what}失败：响应过大（上限 {} MiB）",
            MAX_BODY_BYTES / 1024 / 1024
        )));
    }
    Ok(bytes.to_vec())
}

#[derive(Debug, Deserialize)]
struct RegistryFile {
    #[serde(default)]
    plugins: Vec<RegistryEntry>,
}

#[derive(Debug, Deserialize)]
struct RegistryEntry {
    #[serde(default)]
    package: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    providers: Option<Vec<String>>,
    #[serde(default)]
    community: Option<bool>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    summary: Option<RegistrySummary>,
}

#[derive(Debug, Default, Deserialize)]
struct RegistrySummary {
    #[serde(default)]
    zh: Option<String>,
    #[serde(default)]
    en: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct StatsFile {
    #[serde(default)]
    plugins: HashMap<String, StatsEntry>,
}

#[derive(Debug, Default, Deserialize)]
struct StatsEntry {
    #[serde(default)]
    users: u64,
    #[serde(default)]
    likes: u64,
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|text| !text.trim().is_empty())
}

/// Merges the registry list with the stats map into market items.
pub fn parse_market(registry: &[u8], stats: Option<&[u8]>) -> Result<Vec<MarketItem>, String> {
    let registry: RegistryFile =
        serde_json::from_slice(registry).map_err(|err| format!("解析插件市场数据失败：{err}"))?;
    let stats: HashMap<String, StatsEntry> = stats
        .and_then(|bytes| serde_json::from_slice::<StatsFile>(bytes).ok())
        .map(|file| file.plugins)
        .unwrap_or_default();
    let mut items = Vec::with_capacity(registry.plugins.len());
    for entry in registry.plugins {
        let package = entry.package.trim().to_string();
        if package.is_empty() {
            continue;
        }
        let kind =
            non_empty(entry.kind.map(|value| value.trim().to_string())).unwrap_or_else(|| {
                match entry.providers.as_ref() {
                    Some(providers) if !providers.is_empty() => "provider".to_string(),
                    _ => "other".to_string(),
                }
            });
        // 只收录「供应商接入」一类；中间件与 Magpie 专属的 Agent 集成 / 页面扩展 / 工具扩展不再展示。
        if !is_supported_kind(&kind) {
            continue;
        }
        let summary = entry
            .summary
            .map(|summary| {
                non_empty(summary.zh)
                    .or_else(|| non_empty(summary.en))
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let name = non_empty(entry.name).unwrap_or_else(|| package.clone());
        let (users, likes) = stats
            .get(&package)
            .map(|entry| (entry.users, entry.likes))
            .unwrap_or((0, 0));
        items.push(MarketItem {
            package,
            name,
            supported: true,
            kind,
            summary,
            icon: non_empty(entry.icon),
            users,
            likes,
            community: entry.community.unwrap_or(false),
        });
    }
    Ok(items)
}

/// Fetches `registry.json` and the usage stats, merging them into a snapshot.
/// A failed stats request is not fatal: items simply carry zero counts.
pub async fn fetch_snapshot(client: &reqwest::Client) -> Result<MarketSnapshot, PluginError> {
    let registry = get_json_bytes(
        client,
        REGISTRY_URL,
        "获取 Magpie 插件市场",
        Duration::from_secs(20),
    )
    .await?;
    let stats = match get_json_bytes(
        client,
        STATS_URL,
        "获取 Magpie 插件统计",
        Duration::from_secs(15),
    )
    .await
    {
        Ok(bytes) => Some(bytes),
        Err(err) => {
            tracing::warn!(%err, "failed to fetch Magpie plugin stats; usage counts are left at zero");
            None
        }
    };
    let items = parse_market(&registry, stats.as_deref()).map_err(PluginError::Invalid)?;
    if items.is_empty() {
        return Err(PluginError::Invalid(
            "获取 Magpie 插件市场失败：返回了空的插件列表".into(),
        ));
    }
    Ok(MarketSnapshot {
        updated_at_ms: now_ms(),
        items,
    })
}

/// Fetches a fresh snapshot and writes it to the local cache.
pub async fn refresh(
    store: &PluginStore,
    client: &reqwest::Client,
) -> Result<MarketSnapshot, PluginError> {
    let snapshot = fetch_snapshot(client).await?;
    if let Err(err) = save_cache(store, &snapshot) {
        tracing::warn!(%err, "failed to write plugin market cache");
    }
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGISTRY: &str = r#"{
      "version": 1,
      "plugins": [
        { "package": "@magpie-community/middleware-model-map", "name": "Model Map", "kind": "middleware", "community": true,
          "summary": { "en": "Map models.", "zh": "模型重定向。" } },
        { "package": "@magpie-community/opencode-cursor-auth", "name": "Cursor", "providers": ["cursor"], "community": true,
          "icon": "https://example.com/cursor.png", "summary": { "en": "Cursor plan." } },
        { "package": "@magpie-community/agent-freefall", "kind": "agent", "name": "Freefall" }
      ]
    }"#;

    const STATS: &str = r#"{
      "plugins": {
        "@magpie-community/middleware-model-map": { "users": 996, "new": 12, "likes": 3 },
        "@magpie-community/opencode-cursor-auth": { "users": 4210 }
      },
      "servers": {}
    }"#;

    #[test]
    fn merges_registry_kinds_and_stats() {
        let items = parse_market(REGISTRY.as_bytes(), Some(STATS.as_bytes())).unwrap();
        assert_eq!(items.len(), 1);
        assert!(items.iter().all(|item| item.supported));
        assert!(items.iter().all(|item| item.kind == "provider"));

        let cursor = &items[0];
        assert_eq!(cursor.package, "@magpie-community/opencode-cursor-auth");
        assert_eq!(cursor.kind, "provider");
        assert!(cursor.supported);
        assert_eq!(cursor.summary, "Cursor plan.");
        assert_eq!(
            cursor.icon.as_deref(),
            Some("https://example.com/cursor.png")
        );
        assert_eq!((cursor.users, cursor.likes), (4210, 0));
    }

    #[test]
    fn cached_market_filters_unsupported_kinds() {
        let temp = tempfile::tempdir().unwrap();
        let store = PluginStore::new(temp.path().to_path_buf());
        let snapshot = MarketSnapshot {
            updated_at_ms: 123,
            items: parse_market(REGISTRY.as_bytes(), Some(STATS.as_bytes())).unwrap(),
        };
        // 模拟旧缓存：仍包含 middleware/agent 等 AntX 不再提供的条目。
        let mut legacy = snapshot;
        legacy.items.push(MarketItem {
            package: "@magpie-community/middleware-model-map".into(),
            name: "Model Map".into(),
            kind: "middleware".into(),
            summary: String::new(),
            supported: true,
            icon: None,
            users: 1,
            likes: 0,
            community: true,
        });
        legacy.items.push(MarketItem {
            package: "@magpie-community/agent-freefall".into(),
            name: "Freefall".into(),
            kind: "agent".into(),
            summary: String::new(),
            supported: true,
            icon: None,
            users: 1,
            likes: 0,
            community: true,
        });
        save_cache(&store, &legacy).unwrap();
        let loaded = cached_market(&store).unwrap();
        assert_eq!(loaded.items.len(), 1);
        assert!(loaded
            .items
            .iter()
            .all(|item| item.kind == "provider" && item.supported));
    }

    #[test]
    fn missing_or_broken_stats_leave_counts_at_zero() {
        let items = parse_market(REGISTRY.as_bytes(), None).unwrap();
        assert_eq!(items[0].users, 0);
        let items = parse_market(REGISTRY.as_bytes(), Some(b"not json")).unwrap();
        assert_eq!(items[0].users, 0);
    }

    #[test]
    fn cache_round_trip() {
        let temp = tempfile::tempdir().unwrap();
        let store = PluginStore::new(temp.path().to_path_buf());
        assert!(load_cache(&store).is_none());
        let snapshot = MarketSnapshot {
            updated_at_ms: 123,
            items: parse_market(REGISTRY.as_bytes(), Some(STATS.as_bytes())).unwrap(),
        };
        save_cache(&store, &snapshot).unwrap();
        let loaded = load_cache(&store).unwrap();
        assert_eq!(loaded, snapshot);
    }
}
