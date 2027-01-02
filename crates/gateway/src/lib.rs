//! AgentX gateway library: embeddable HTTP server and management API.
#![forbid(unsafe_code)]

mod affinity;
mod agent_profiles;
mod api;
mod balance;
mod capabilities;
mod client_identity;
mod diagnostics;
mod error;
mod favicon;
mod fingerprint;
mod model_status;
mod optional_fields;
mod plugin_bridge;
mod probe;
mod provider_plugins_api;
mod proxy;
mod quota_order;
mod resting;
mod route_trace;
mod security;
mod subscription;
mod upstream;

pub use agentx_config as config;
pub use error::ApiError;

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agentx_auth::{AuthEndpoints, CredentialVault};
use agentx_config::{AppConfig, ConfigStore, PreferencesConfig, ProxyMode};
use agentx_usage::UsageStore;
use axum::Router;
use reqwest::Client;
use tokio::sync::RwLock;

/// Reads the Windows "Internet Settings" system proxy and converts it to a
/// reqwest proxy URL. reqwest's default system proxy only reads env vars, so
/// without this the gateway bypasses the proxy configured in Windows.
#[cfg(windows)]
fn system_proxy_url() -> Option<String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    use winreg::RegKey;

    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings",
            KEY_READ,
        )
        .ok()?;
    let enabled: u32 = key.get_value("ProxyEnable").unwrap_or(0);
    if enabled == 0 {
        return None;
    }
    let raw: String = key.get_value("ProxyServer").ok()?;
    parse_windows_proxy_server(&raw)
}

#[cfg(not(windows))]
fn system_proxy_url() -> Option<String> {
    None
}

fn normalize_proxy_addr(addr: &str, fallback_scheme: &str) -> Option<String> {
    let addr = addr.trim();
    if addr.is_empty() {
        return None;
    }
    if addr.contains("://") {
        Some(addr.to_string())
    } else {
        Some(format!("{fallback_scheme}://{addr}"))
    }
}

/// Parses Windows `ProxyServer` values: either `host:port` or a per-scheme
/// list such as `http=host:port;https=host:port;socks=host:port`.
fn parse_windows_proxy_server(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if !raw.contains('=') {
        return normalize_proxy_addr(raw, "http");
    }
    let mut http = None;
    let mut https = None;
    let mut socks = None;
    for part in raw.split(';') {
        let Some((name, value)) = part.trim().split_once('=') else {
            continue;
        };
        match name.trim().to_ascii_lowercase().as_str() {
            "http" => http = Some(value.trim()),
            "https" => https = Some(value.trim()),
            "socks" => socks = Some(value.trim()),
            _ => {}
        }
    }
    if let Some(addr) = https.or(http) {
        return normalize_proxy_addr(addr, "http");
    }
    socks.and_then(|addr| normalize_proxy_addr(addr, "socks5"))
}

fn apply_proxy(builder: reqwest::ClientBuilder, proxy_url: &str) -> reqwest::ClientBuilder {
    match reqwest::Proxy::all(proxy_url) {
        Ok(proxy) => {
            builder.proxy(proxy.no_proxy(reqwest::NoProxy::from_string("localhost,127.0.0.1,::1")))
        }
        Err(_) => builder,
    }
}

fn http_client_builder(preferences: &PreferencesConfig) -> reqwest::ClientBuilder {
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .user_agent(format!("agentx/{}", env!("CARGO_PKG_VERSION")));
    match preferences.proxy_mode {
        ProxyMode::System => match system_proxy_url() {
            Some(proxy_url) => builder = apply_proxy(builder, &proxy_url),
            None => {}
        },
        ProxyMode::Off => builder = builder.no_proxy(),
        // Loopback (the local plugin bridge) never goes through the proxy.
        ProxyMode::Manual => builder = apply_proxy(builder, preferences.proxy_url.trim()),
    };
    builder
}

/// Builds the outbound HTTP client honoring the persisted proxy preference.
fn build_http_client(preferences: &PreferencesConfig) -> anyhow::Result<Client> {
    Ok(http_client_builder(preferences).build()?)
}

/// Client that leaves redirects to callers (used where each hop must be
/// validated, such as the public web_fetch tool).
pub(crate) fn build_no_redirect_client(preferences: &PreferencesConfig) -> anyhow::Result<Client> {
    Ok(http_client_builder(preferences)
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

fn default_http_client() -> anyhow::Result<Client> {
    Ok(Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .user_agent(format!("agentx/{}", env!("CARGO_PKG_VERSION")))
        .build()?)
}

/// Shared application state behind handlers.
#[derive(Clone)]
pub struct AppState {
    pub(crate) inner: Arc<Inner>,
}

/// Address the gateway listener is actually bound to at runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GatewayRuntime {
    pub bind: String,
    pub port: u16,
}

pub(crate) struct Inner {
    pub config_store: ConfigStore,
    pub config: RwLock<AppConfig>,
    pub runtime_gateway: RwLock<Option<GatewayRuntime>>,
    pub usage_store: UsageStore,
    pub http: Client,
    pub started_at: Instant,
    /// Round-robin cursor per provider for the API key pool.
    pub key_cursors: Mutex<HashMap<String, usize>>,
    /// Round-robin cursor per provider for subscription accounts.
    pub account_cursors: Mutex<HashMap<String, usize>>,
    /// Round-robin cursor per routing group (strategies that rotate candidates).
    pub group_cursors: Mutex<HashMap<String, usize>>,
    /// Session-to-credential stickiness table for prompt cache locality.
    pub affinity: Mutex<affinity::AffinityStore>,
    /// Credentials cooling down after auth/rate/transient failures.
    pub resting: Mutex<resting::RestingStore>,
    /// Optional request fields refused by a provider (keyed by provider, protocol, field).
    pub unsupported_fields: Mutex<HashSet<String>>,
    /// Encrypted OAuth token vault.
    pub vault: CredentialVault,
    pub auth_endpoints: AuthEndpoints,
    /// In-flight subscription sign-ins (Claude waiting for pasted code, Codex polling).
    pub login_sessions: subscription::SessionMap,
    /// Serializes token refreshes per account so rotating refresh tokens are never spent twice.
    pub refresh_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Home directory scanned for coding-agent configs.
    pub agent_home: PathBuf,
    /// Whether to honor CLAUDE_CONFIG_DIR / CODEX_HOME overrides (production only).
    pub agent_env_overrides: bool,
    /// Installed 「供应商接入」 plugins (Node provider host) and the plugin market.
    pub plugins: agentx_plugins::PluginManager,
    /// Random path segment guarding the local plugin bridge
    /// (`/__plugin_bridge/{bridge_token}/...`).
    pub bridge_token: String,
    /// Website favicon cache for API providers.
    pub favicons: favicon::FaviconCache,
    /// Relay balance lookups for API-key providers.
    pub balances: balance::BalanceCache,
    /// Outbound request protection (masking, placeholder restore, code egress).
    pub security: Arc<security::SecurityEngine>,
    /// Shared runtime state for media/search capability adapters.
    pub capabilities: capabilities::CapabilityRuntime,
    /// 模型指纹检测任务与本地历史。
    pub fingerprints: Arc<fingerprint::FingerprintStore>,
    /// 最近请求的路由尝试记录（内存环形缓冲）。
    pub route_traces: Mutex<route_trace::RouteTraceStore>,
    /// 因上游提示模型不存在或已废弃而临时下架的模型。
    pub model_status: model_status::DelistedModelStore,
    /// Agent 配置方案（模型选择快照）。
    pub agent_profiles: agent_profiles::AgentProfileStore,
}

impl AppState {
    /// Builds state from an explicit config file path and usage log path.
    pub async fn load(config_path: PathBuf, usage_path: PathBuf) -> anyhow::Result<Self> {
        Self::load_with_endpoints(config_path, usage_path, AuthEndpoints::default()).await
    }

    /// Same as [`AppState::load`] with overridable OAuth endpoints (used by tests).
    pub async fn load_with_endpoints(
        config_path: PathBuf,
        usage_path: PathBuf,
        auth_endpoints: AuthEndpoints,
    ) -> anyhow::Result<Self> {
        Self::load_inner(
            config_path,
            usage_path,
            auth_endpoints,
            agentx_agents::home_dir(),
            true,
        )
        .await
    }

    /// Uses an isolated agent home directory (no env overrides), for agent tests.
    pub async fn load_with_agent_home(
        config_path: PathBuf,
        usage_path: PathBuf,
        agent_home: PathBuf,
    ) -> anyhow::Result<Self> {
        Self::load_inner(
            config_path,
            usage_path,
            AuthEndpoints::default(),
            agent_home,
            false,
        )
        .await
    }

    async fn load_inner(
        config_path: PathBuf,
        usage_path: PathBuf,
        auth_endpoints: AuthEndpoints,
        agent_home: PathBuf,
        agent_env_overrides: bool,
    ) -> anyhow::Result<Self> {
        let store = ConfigStore::new(config_path);
        let config = store.load_or_init().await?;

        let usage_store = UsageStore::new(usage_path);
        usage_store.init().await?;

        let vault_dir = store
            .path()
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let vault = CredentialVault::new(vault_dir.join("credentials.enc"));

        let http = match build_http_client(&config.preferences) {
            Ok(client) => client,
            Err(err) => {
                tracing::warn!(%err, "invalid outbound proxy configuration; falling back to default network settings");
                default_http_client()?
            }
        };

        let plugins = agentx_plugins::PluginManager::new(vault_dir.clone());
        let favicons = favicon::FaviconCache::new(vault_dir.join("favicons"));
        let security = Arc::new(security::SecurityEngine::load(&vault_dir));
        let data_dir = usage_store
            .path()
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| vault_dir.clone());
        let fingerprints = Arc::new(fingerprint::FingerprintStore::load(
            fingerprint::history_path_in(&data_dir),
        ));
        let model_status = model_status::DelistedModelStore::load(model_status::store_path_in(&data_dir));
        let agent_profiles =
            agent_profiles::AgentProfileStore::load(agent_profiles::store_path_in(&data_dir));

        let state = Self {
            inner: Arc::new(Inner {
                config_store: store,
                config: RwLock::new(config),
                runtime_gateway: RwLock::new(None),
                usage_store,
                http,
                started_at: Instant::now(),
                key_cursors: Mutex::new(HashMap::new()),
                account_cursors: Mutex::new(HashMap::new()),
                group_cursors: Mutex::new(HashMap::new()),
                affinity: Mutex::new(affinity::AffinityStore::default()),
                resting: Mutex::new(resting::RestingStore::default()),
                unsupported_fields: Mutex::new(HashSet::new()),
                vault,
                auth_endpoints,
                login_sessions: Arc::new(Mutex::new(HashMap::new())),
                refresh_locks: Mutex::new(HashMap::new()),
                agent_home,
                agent_env_overrides,
                plugins,
                bridge_token: uuid::Uuid::new_v4().simple().to_string(),
                favicons,
                balances: balance::BalanceCache::default(),
                security,
                capabilities: capabilities::CapabilityRuntime::default(),
                fingerprints,
                route_traces: Mutex::new(route_trace::RouteTraceStore::default()),
                model_status,
                agent_profiles,
            }),
        };
        let scheduler = state.clone();
        tokio::spawn(async move {
            let mut wait = Duration::from_secs(15);
            loop {
                tokio::time::sleep(wait).await;
                let ran = scheduler
                    .inner
                    .plugins
                    .providers()
                    .run_auto_checkins()
                    .await;
                wait = if ran {
                    Duration::from_secs(30 * 60)
                } else {
                    Duration::from_secs(15)
                };
            }
        });
        Ok(state)
    }

    pub async fn config_snapshot(&self) -> AppConfig {
        self.inner.config.read().await.clone()
    }

    /// Records the address the gateway listener actually bound to.
    pub(crate) async fn record_runtime_addr(&self, addr: SocketAddr) {
        let mut guard = self.inner.runtime_gateway.write().await;
        *guard = Some(GatewayRuntime {
            bind: addr.ip().to_string(),
            port: addr.port(),
        });
    }

    pub(crate) async fn runtime_snapshot(&self) -> Option<GatewayRuntime> {
        self.inner.runtime_gateway.read().await.clone()
    }

    /// Returns the next round-robin start index for a provider's key pool.
    pub(crate) fn next_key_start(&self, provider_id: &str, key_count: usize) -> usize {
        if key_count <= 1 {
            return 0;
        }
        let mut cursors = self
            .inner
            .key_cursors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cursor = cursors.entry(provider_id.to_string()).or_insert(0);
        let start = *cursor % key_count;
        *cursor = cursor.wrapping_add(1);
        start
    }

    /// Returns the next round-robin start index for a provider's subscription accounts.
    pub(crate) fn next_account_start(&self, provider_id: &str, account_count: usize) -> usize {
        if account_count <= 1 {
            return 0;
        }
        let mut cursors = self
            .inner
            .account_cursors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cursor = cursors.entry(provider_id.to_string()).or_insert(0);
        let start = *cursor % account_count;
        *cursor = cursor.wrapping_add(1);
        start
    }

    /// Returns the next round-robin start index for a routing group's candidates.
    pub(crate) fn next_group_start(&self, group_id: &str, candidate_count: usize) -> usize {
        if candidate_count <= 1 {
            return 0;
        }
        let mut cursors = self
            .inner
            .group_cursors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cursor = cursors.entry(group_id.to_string()).or_insert(0);
        let start = *cursor % candidate_count;
        *cursor = cursor.wrapping_add(1);
        start
    }

    pub(crate) fn record_route_trace(&self, trace: route_trace::RouteTrace) {
        self.inner
            .route_traces
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(trace);
    }

    pub(crate) fn route_traces_snapshot(&self) -> Vec<route_trace::RouteTrace> {
        self.inner
            .route_traces
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .list()
    }

    pub(crate) fn active_delisted_models(&self) -> Vec<model_status::DelistedModel> {
        self.inner.model_status.active(crate::now_ms())
    }

    pub(crate) fn is_model_delisted(&self, provider_id: &str, upstream_model: &str) -> bool {
        self.inner
            .model_status
            .is_active(provider_id, upstream_model, crate::now_ms())
    }

    pub(crate) fn mark_model_delisted(
        &self,
        provider_id: &str,
        provider_name: &str,
        upstream_model: &str,
        reason: &str,
        status: Option<u16>,
    ) -> bool {
        self.inner.model_status.mark(
            provider_id,
            provider_name,
            upstream_model,
            reason,
            status,
            crate::now_ms(),
        )
    }

    pub(crate) fn restore_delisted_model(&self, provider_id: &str, upstream_model: &str) -> bool {
        self.inner.model_status.clear(provider_id, upstream_model)
    }

    pub(crate) fn preferred_affinity(&self, key: &str) -> Option<affinity::AffinityTarget> {
        self.inner
            .affinity
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .preferred(key)
    }

    pub(crate) fn remember_affinity(&self, key: String, target: affinity::AffinityTarget) {
        self.inner
            .affinity
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remember(key, target);
    }

    pub(crate) fn forget_affinity(&self, key: &str) {
        self.inner
            .affinity
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .forget(key);
    }

    pub(crate) fn credential_is_resting(&self, id: &str) -> bool {
        self.inner
            .resting
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_resting(id, Instant::now())
    }

    pub(crate) fn rest_credential(&self, id: String, duration: Duration) {
        if duration.is_zero() {
            return;
        }
        self.inner
            .resting
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .rest(id, Instant::now() + duration);
    }

    pub(crate) fn clear_credential_rest(&self, id: &str) {
        self.inner
            .resting
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear(id);
    }

    pub(crate) fn is_field_unsupported(
        &self,
        provider_id: &str,
        protocol: &str,
        field: &str,
    ) -> bool {
        let key = format!("{provider_id}\0{protocol}\0{field}");
        self.inner
            .unsupported_fields
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(&key)
    }

    pub(crate) fn mark_field_unsupported(&self, provider_id: &str, protocol: &str, field: &str) {
        let key = format!("{provider_id}\0{protocol}\0{field}");
        self.inner
            .unsupported_fields
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key);
    }

    pub(crate) fn account_refresh_lock(&self, account_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self
            .inner
            .refresh_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        locks
            .entry(account_id.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    /// Atomically replaces configuration in memory and on disk.
    pub async fn persist_config(&self, next: AppConfig) -> Result<(), agentx_config::ConfigError> {
        self.inner.config_store.save(&next).await?;
        let mut guard = self.inner.config.write().await;
        *guard = next;
        Ok(())
    }
}

/// Builds the axum router for management and protocol endpoints.
pub fn router(state: AppState) -> Router {
    api::router(state)
}

/// Starts loading the built-in subscription provider host in the background.
fn spawn_provider_start(state: &AppState) {
    state.inner.plugins.kick_providers(&state.inner.http);
    // Once the plugin catalog settles, resync connected agents so existing
    // configs pick up their per-agent gateway key (used for usage attribution).
    let state = state.clone();
    tokio::spawn(async move {
        for _ in 0..60 {
            let settled =
                state.inner.plugins.providers().with_catalog(|catalog| {
                    catalog.state != "starting" && catalog.state != "unloaded"
                });
            if settled {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        api::agents::resync_connected_agents(&state).await;
    });
}

/// Binds and serves the gateway on `addr` until shutdown is signalled.
pub async fn serve_listener(
    listener: tokio::net::TcpListener,
    state: AppState,
) -> anyhow::Result<()> {
    if let Ok(addr) = listener.local_addr() {
        state.record_runtime_addr(addr).await;
    }
    spawn_provider_start(&state);
    axum::serve(listener, router(state))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

/// Serves on an already-bound listener without handling process signals;
/// intended for embedding inside the desktop shell.
pub async fn run_listener(
    listener: tokio::net::TcpListener,
    state: AppState,
) -> anyhow::Result<()> {
    if let Ok(addr) = listener.local_addr() {
        state.record_runtime_addr(addr).await;
    }
    spawn_provider_start(&state);
    axum::serve(listener, router(state)).await?;
    Ok(())
}

/// Binds `bind:port` and serves until `shutdown` resolves.
pub async fn serve_until<F>(
    state: AppState,
    bind: &str,
    port: u16,
    shutdown: F,
) -> anyhow::Result<SocketAddr>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let listener = tokio::net::TcpListener::bind((bind, port)).await?;
    let local_addr = listener.local_addr()?;
    state.record_runtime_addr(local_addr).await;
    spawn_provider_start(&state);
    tokio::spawn(async move {
        if let Err(err) = axum::serve(listener, router(state))
            .with_graceful_shutdown(shutdown)
            .await
        {
            tracing::error!(%err, "gateway server exited with error");
        }
    });
    Ok(local_addr)
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod proxy_tests {
    use super::*;

    #[test]
    fn parses_plain_and_per_scheme_windows_proxy_values() {
        assert_eq!(
            parse_windows_proxy_server("127.0.0.1:7890").as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(
            parse_windows_proxy_server(
                "http=127.0.0.1:7890;https=127.0.0.1:7891;socks=127.0.0.1:7892"
            )
            .as_deref(),
            Some("http://127.0.0.1:7891")
        );
        assert_eq!(
            parse_windows_proxy_server("socks=127.0.0.1:1080").as_deref(),
            Some("socks5://127.0.0.1:1080")
        );
        assert_eq!(parse_windows_proxy_server("  "), None);
    }
}
