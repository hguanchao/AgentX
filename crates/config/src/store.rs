use std::collections::{HashMap, HashSet};
use std::env;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::capabilities::CapabilitiesConfig;
use crate::model::{GatewayConfig, ProviderConfig};
use crate::route_group::RouteGroupConfig;

/// How the desktop shell handles closing the main window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CloseBehavior {
    #[default]
    Tray,
    Quit,
}

fn default_toast_duration_ms() -> u32 {
    4800
}

fn default_ui_scale() -> u32 {
    100
}

/// How outbound requests to upstream providers connect to the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProxyMode {
    #[default]
    System,
    Manual,
    Off,
}

/// Whether interface animations are reduced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReduceMotionMode {
    #[default]
    System,
    On,
    Off,
}

/// What AgentX does when a protected value is found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SecurityAction {
    #[default]
    Mask,
    Warn,
    Block,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SecurityRule {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub regex: String,
}

fn security_default_true() -> bool {
    true
}

fn default_code_action() -> SecurityAction {
    SecurityAction::Warn
}

fn default_code_max_files() -> u32 {
    50
}

fn default_code_max_bytes() -> u64 {
    2 * 1024 * 1024
}

/// Outbound request protection applied before requests leave AgentX.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "security_default_true", rename = "maskSecrets")]
    pub protect_secrets: bool,
    #[serde(default = "security_default_true", rename = "maskPersonal")]
    pub protect_personal: bool,
    #[serde(default = "security_default_true", rename = "maskCode")]
    pub protect_code: bool,
    #[serde(default)]
    pub secrets_action: SecurityAction,
    #[serde(default)]
    pub personal_action: SecurityAction,
    #[serde(default = "default_code_action")]
    pub code_action: SecurityAction,
    #[serde(default)]
    pub custom_words: Vec<String>,
    #[serde(default)]
    pub words_any_case: bool,
    #[serde(default)]
    pub words_whole: bool,
    #[serde(default)]
    pub custom_rules: Vec<SecurityRule>,
    #[serde(default)]
    pub allowlist: Vec<String>,
    #[serde(default)]
    pub skipped_providers: Vec<String>,
    #[serde(default = "default_code_max_files")]
    pub code_max_files: u32,
    #[serde(default = "default_code_max_bytes")]
    pub code_max_bytes: u64,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            protect_secrets: true,
            protect_personal: true,
            protect_code: true,
            secrets_action: SecurityAction::Mask,
            personal_action: SecurityAction::Mask,
            code_action: SecurityAction::Warn,
            custom_words: Vec::new(),
            words_any_case: false,
            words_whole: false,
            custom_rules: Vec::new(),
            allowlist: Vec::new(),
            skipped_providers: Vec::new(),
            code_max_files: default_code_max_files(),
            code_max_bytes: default_code_max_bytes(),
        }
    }
}

/// Desktop preferences persisted alongside gateway configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreferencesConfig {
    #[serde(default)]
    pub close_behavior: CloseBehavior,
    #[serde(default)]
    pub start_minimized: bool,
    #[serde(default = "default_toast_duration_ms")]
    pub toast_duration_ms: u32,
    #[serde(default)]
    pub sticky_error_toasts: bool,
    /// Agents whose local session files must not be scanned by the Sessions page.
    #[serde(default)]
    pub disabled_session_sources: Vec<String>,
    /// Interface zoom percentage: 90, 100, 110 or 125.
    #[serde(default = "default_ui_scale")]
    pub ui_scale: u32,
    #[serde(default)]
    pub reduce_motion: ReduceMotionMode,
    #[serde(default)]
    pub proxy_mode: ProxyMode,
    #[serde(default)]
    pub proxy_url: String,
}

impl Default for PreferencesConfig {
    fn default() -> Self {
        Self {
            close_behavior: CloseBehavior::Tray,
            start_minimized: false,
            toast_duration_ms: default_toast_duration_ms(),
            sticky_error_toasts: false,
            disabled_session_sources: Vec::new(),
            ui_scale: default_ui_scale(),
            reduce_motion: ReduceMotionMode::System,
            proxy_mode: ProxyMode::System,
            proxy_url: String::new(),
        }
    }
}

/// Top-level AgentX configuration file (`config.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub gateway: GatewayConfig,
    #[serde(default)]
    pub providers: Vec<ProviderConfig>,
    /// 用户定义的模型路由组：把多个 `供应商ID/模型ID` 候选组合成 `group/<id>` 虚拟模型。
    #[serde(default)]
    pub route_groups: Vec<RouteGroupConfig>,
    /// 按 Agent 限定可见模型（`agentId → 模型 ID / 前缀通配 / *`；空列表或缺省表示全部可见）。
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub agent_model_scopes: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub preferences: PreferencesConfig,
    #[serde(default)]
    pub security: SecurityConfig,
    #[serde(default)]
    pub capabilities: CapabilitiesConfig,
}

fn default_version() -> u32 {
    1
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: default_version(),
            gateway: GatewayConfig::default(),
            providers: Vec::new(),
            route_groups: Vec::new(),
            agent_model_scopes: HashMap::new(),
            preferences: PreferencesConfig::default(),
            security: SecurityConfig::default(),
            capabilities: CapabilitiesConfig::default(),
        }
    }
}

impl AppConfig {
    pub fn validate(&self) -> Result<(), ConfigError> {
        let mut ids = HashSet::with_capacity(self.providers.len());
        for provider in &self.providers {
            provider.validate_fields().map_err(ConfigError::Invalid)?;
            if !ids.insert(provider.id.as_str()) {
                return Err(ConfigError::Invalid(format!(
                    "duplicate provider id `{}`",
                    provider.id
                )));
            }
        }
        if self.gateway.bind.trim().is_empty() {
            return Err(ConfigError::Invalid(
                "gateway.bind must not be empty".into(),
            ));
        }
        let mut group_ids = HashSet::with_capacity(self.route_groups.len());
        for group in &self.route_groups {
            group.validate().map_err(ConfigError::Invalid)?;
            if !group_ids.insert(group.id.as_str()) {
                return Err(ConfigError::Invalid(format!(
                    "路由组 ID「{}」重复",
                    group.id
                )));
            }
        }
        let mut key_ids = HashSet::with_capacity(self.gateway.keys.len());
        let mut key_names = HashSet::with_capacity(self.gateway.keys.len());
        let mut key_secrets = HashSet::with_capacity(self.gateway.keys.len());
        let base_key = self
            .gateway
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        for key in &self.gateway.keys {
            key.validate().map_err(ConfigError::Invalid)?;
            if !key_ids.insert(key.id.as_str()) {
                return Err(ConfigError::Invalid(format!(
                    "网关密钥 ID「{}」重复",
                    key.id
                )));
            }
            if !key_names.insert(key.name.trim()) {
                return Err(ConfigError::Invalid(format!(
                    "网关密钥名称「{}」重复",
                    key.name.trim()
                )));
            }
            if !key_secrets.insert(key.key.trim()) {
                return Err(ConfigError::Invalid(format!(
                    "网关密钥「{}」的密钥值重复",
                    key.name.trim()
                )));
            }
            if base_key == Some(key.key.trim()) {
                return Err(ConfigError::Invalid(format!(
                    "网关密钥「{}」不能与主 API Key 相同",
                    key.name.trim()
                )));
            }
        }
        self.capabilities.validate().map_err(ConfigError::Invalid)?;
        for (agent_id, patterns) in &self.agent_model_scopes {
            if agent_id.trim().is_empty() {
                return Err(ConfigError::Invalid(
                    "Agent 可见模型配置缺少 Agent ID".into(),
                ));
            }
            for pattern in patterns {
                let pattern = pattern.trim();
                if pattern.is_empty() || pattern.chars().count() > 200 {
                    return Err(ConfigError::Invalid(format!(
                        "Agent「{agent_id}」的可见模型范围包含无效条目"
                    )));
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("configuration I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("configuration parse error at {path}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

impl ConfigError {
    pub(crate) fn io_err(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }

    pub(crate) fn parse_err(path: &Path, source: serde_json::Error) -> Self {
        Self::Parse {
            path: path.to_path_buf(),
            source,
        }
    }
}

/// Configuration root directory (`~/.config/agentx` or `%APPDATA%\agentx`).
pub fn default_config_dir() -> PathBuf {
    if cfg!(windows) {
        if let Some(appdata) = env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("agentx");
        }
    } else if let Some(xdg) = env::var_os("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("agentx");
        }
    }
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config")
        .join("agentx")
}

pub fn default_config_path() -> PathBuf {
    default_config_dir().join("config.json")
}

/// Data directory for usage logs and runtime state.
pub fn default_data_dir() -> PathBuf {
    if !cfg!(windows) {
        if let Some(xdg) = env::var_os("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("agentx");
            }
        }
        if let Some(home) = env::var_os("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("agentx");
        }
    }
    default_config_dir()
}

/// Reads and atomically writes `config.json`.
#[derive(Debug, Clone)]
pub struct ConfigStore {
    path: PathBuf,
}

impl ConfigStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads configuration, or returns defaults when no file exists yet.
    pub async fn load(&self) -> Result<AppConfig, ConfigError> {
        match tokio::fs::read_to_string(&self.path).await {
            Ok(raw) => {
                let cfg = serde_json::from_str::<AppConfig>(&raw)
                    .map_err(|e| ConfigError::parse_err(&self.path, e))?;
                cfg.validate()?;
                Ok(cfg)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(AppConfig::default()),
            Err(err) => Err(ConfigError::io_err(&self.path, err)),
        }
    }

    /// Loads configuration and persists defaults if no file exists yet.
    /// Also backfills a generated gateway API key when one is missing.
    pub async fn load_or_init(&self) -> Result<AppConfig, ConfigError> {
        let exists = tokio::fs::try_exists(&self.path)
            .await
            .map_err(|e| ConfigError::io_err(&self.path, e))?;
        let mut cfg = if exists {
            self.load().await?
        } else {
            AppConfig::default()
        };
        let needs_key = cfg
            .gateway
            .api_key
            .as_deref()
            .is_none_or(|key| key.trim().is_empty());
        if needs_key {
            cfg.gateway.api_key = Some(crate::generate_gateway_api_key());
        }
        if !exists || needs_key {
            self.save(&cfg).await?;
        }
        Ok(cfg)
    }

    /// Validates and atomically replaces the configuration file.
    pub async fn save(&self, cfg: &AppConfig) -> Result<(), ConfigError> {
        cfg.validate()?;
        if let Some(parent) = self.path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| ConfigError::io_err(parent, e))?;
        }

        let mut json =
            serde_json::to_string_pretty(cfg).map_err(|e| ConfigError::parse_err(&self.path, e))?;
        json.push('\n');

        let tmp_name = format!(".config.json.tmp-{}", std::process::id());
        let tmp_path = self
            .path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(tmp_name);

        tokio::fs::write(&tmp_path, json.as_bytes())
            .await
            .map_err(|e| ConfigError::io_err(&tmp_path, e))?;

        if let Err(err) = tokio::fs::rename(&tmp_path, &self.path).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(ConfigError::io_err(&self.path, err));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentx_core::Protocol;
    use std::collections::HashMap;

    fn provider(id: &str) -> ProviderConfig {
        ProviderConfig {
            id: id.into(),
            name: id.into(),
            protocol: Protocol::OpenAi,
            base_url: "https://api.example.com/v1".into(),
            base_urls: HashMap::new(),
            auth_mode: crate::model::AuthMode::ApiKey,
            subscription_kind: None,
            api_keys: vec!["sk-test".into()],
            accounts: vec![],
            models: vec!["m".into()],
            available_models: Vec::new(),
            model_map: HashMap::new(),
            model_settings: HashMap::new(),
            enabled: true,
            accent: "#6E73F7".into(),
            headers: HashMap::new(),
            extra_body: HashMap::new(),
            client_identity: agentx_core::ClientIdentity::Passthrough,
        }
    }

    #[tokio::test]
    async fn missing_file_returns_defaults_and_init_persists() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("config.json");
        let store = ConfigStore::new(&path);
        assert_eq!(store.load().await.unwrap(), AppConfig::default());

        let cfg = store.load_or_init().await.unwrap();
        assert!(path.exists());
        assert!(cfg
            .gateway
            .api_key
            .as_deref()
            .is_some_and(|key| key.starts_with("sk-")));
        assert_eq!(store.load().await.unwrap(), cfg);
        // Reloading preserves the existing key instead of rotating it.
        assert_eq!(store.load_or_init().await.unwrap(), cfg);
    }

    #[tokio::test]
    async fn roundtrip_and_validation_enforced() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(dir.path().join("config.json"));
        let cfg = AppConfig {
            providers: vec![provider("a"), provider("b")],
            ..AppConfig::default()
        };
        store.save(&cfg).await.unwrap();
        assert_eq!(store.load().await.unwrap(), cfg);

        let mut bad = cfg.clone();
        bad.providers[1].id = "a".into();
        assert!(store.save(&bad).await.is_err());
        assert_eq!(store.load().await.unwrap(), cfg);
    }

    #[tokio::test]
    async fn corrupted_json_is_reported_not_silently_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        tokio::fs::write(&path, b"{ broken").await.unwrap();
        let store = ConfigStore::new(&path);
        assert!(matches!(store.load().await, Err(ConfigError::Parse { .. })));
        assert_eq!(tokio::fs::read_to_string(&path).await.unwrap(), "{ broken");
    }

    #[tokio::test]
    async fn legacy_config_without_preferences_loads_defaults_and_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        tokio::fs::write(&path, br#"{"version":1,"gateway":{},"providers":[]}"#)
            .await
            .unwrap();
        let store = ConfigStore::new(&path);
        let cfg = store.load().await.unwrap();
        assert_eq!(cfg.preferences, PreferencesConfig::default());

        let mut updated = cfg.clone();
        updated.preferences.close_behavior = CloseBehavior::Quit;
        updated.preferences.start_minimized = true;
        updated.preferences.toast_duration_ms = 7000;
        updated.preferences.sticky_error_toasts = true;
        updated.preferences.disabled_session_sources = vec!["codex".into()];
        store.save(&updated).await.unwrap();
        assert_eq!(store.load().await.unwrap(), updated);
    }

    #[tokio::test]
    async fn route_groups_roundtrip_and_validate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let store = ConfigStore::new(&path);
        let mut cfg = AppConfig {
            providers: vec![provider("a")],
            ..AppConfig::default()
        };
        cfg.route_groups.push(crate::RouteGroupConfig {
            id: "fast".into(),
            name: "快速".into(),
            enabled: true,
            strategy: crate::RouteGroupStrategy::RoundRobin,
            candidates: vec!["a/m".into()],
        });
        store.save(&cfg).await.unwrap();
        let loaded = store.load().await.unwrap();
        assert_eq!(loaded.route_groups, cfg.route_groups);
        let json = serde_json::to_value(&loaded).unwrap();
        assert_eq!(json["routeGroups"][0]["strategy"], "roundRobin");
        assert_eq!(json["routeGroups"][0]["candidates"], serde_json::json!(["a/m"]));

        let mut duplicate = cfg.clone();
        duplicate.route_groups.push(duplicate.route_groups[0].clone());
        assert!(matches!(store.save(&duplicate).await, Err(ConfigError::Invalid(_))));

        let mut bad_candidate = cfg.clone();
        bad_candidate.route_groups[0].candidates = vec!["m".into()];
        assert!(matches!(store.save(&bad_candidate).await, Err(ConfigError::Invalid(_))));

        let legacy: AppConfig = serde_json::from_str(r#"{"version":1,"providers":[]}"#).unwrap();
        assert!(legacy.route_groups.is_empty());
    }
}
