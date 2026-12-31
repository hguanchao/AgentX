#![forbid(unsafe_code)]

mod backup;
mod claude;
mod codex;
mod env_file;
mod fsutil;
mod gemini;
mod json_file;
mod pi;
mod qoder;
mod workbuddy;
mod zcode;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use fsutil::default_home_dir;

#[derive(Debug, Error)]
pub enum AgentError {
    #[error("未知的 Agent：{0}")]
    UnknownAgent(String),
    #[error("模型名不能为空，或包含非法字符")]
    InvalidModel,
    #[error("没有可恢复的原始配置备份")]
    NoBackup,
    #[error("{0}")]
    Config(String),
    #[error("读写配置文件失败（{path}）：{source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

impl AgentError {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_string_lossy().into_owned(),
            source,
        }
    }

    pub(crate) fn config(message: impl Into<String>) -> Self {
        Self::Config(message.into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentId {
    ClaudeCode,
    Codex,
    GeminiCli,
    Pi,
    ZCode,
    Qoder,
    WorkBuddy,
}

impl AgentId {
    pub const ALL: [AgentId; 7] = [
        AgentId::ClaudeCode,
        AgentId::Codex,
        AgentId::GeminiCli,
        AgentId::Pi,
        AgentId::ZCode,
        AgentId::Qoder,
        AgentId::WorkBuddy,
    ];

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "claude-code" => Some(Self::ClaudeCode),
            "codex" => Some(Self::Codex),
            "gemini-cli" => Some(Self::GeminiCli),
            "pi" => Some(Self::Pi),
            "zcode" => Some(Self::ZCode),
            "qoder" => Some(Self::Qoder),
            "workbuddy" => Some(Self::WorkBuddy),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::GeminiCli => "gemini-cli",
            Self::Pi => "pi",
            Self::ZCode => "zcode",
            Self::Qoder => "qoder",
            Self::WorkBuddy => "workbuddy",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::GeminiCli => "Gemini CLI",
            Self::Pi => "Pi",
            Self::ZCode => "ZCode",
            Self::Qoder => "Qoder",
            Self::WorkBuddy => "WorkBuddy",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Anthropic 编码 Agent",
            Self::Codex => "OpenAI 编码 Agent",
            Self::GeminiCli => "Google 编码 Agent",
            Self::Pi => "开源终端编码 Agent",
            Self::ZCode => "Z.ai 桌面编码 Agent",
            Self::Qoder => "Alibaba 编码 Agent",
            Self::WorkBuddy => "腾讯桌面智能体",
        }
    }
}

/// Local directories and gateway endpoint used by the agent adapters.
#[derive(Debug, Clone)]
pub struct AgentContext {
    pub(crate) claude_dir: PathBuf,
    pub(crate) codex_dir: PathBuf,
    pub(crate) gemini_dir: PathBuf,
    pub(crate) pi_dir: PathBuf,
    pub(crate) zcode_dir: PathBuf,
    pub(crate) qoder_dir: PathBuf,
    pub(crate) workbuddy_dir: PathBuf,
    pub(crate) backup_dir: PathBuf,
    pub(crate) gateway_base_url: String,
    pub(crate) api_key: String,
}

impl AgentContext {
    /// Fixed layout under `home_dir` (used by tests and explicit-home callers).
    pub fn new(
        home_dir: impl AsRef<Path>,
        backup_dir: impl Into<PathBuf>,
        gateway_base_url: impl Into<String>,
        api_key: impl Into<String>,
    ) -> Self {
        let home = home_dir.as_ref();
        let qoder_dir = if home.join(".qoder").exists() || !home.join(".qoder-cn").exists() {
            home.join(".qoder")
        } else {
            home.join(".qoder-cn")
        };
        let workbuddy_dir =
            if home.join(".workbuddy").exists() || !home.join(".workbuddy-ai").exists() {
                home.join(".workbuddy")
            } else {
                home.join(".workbuddy-ai")
            };
        Self {
            claude_dir: home.join(".claude"),
            codex_dir: home.join(".codex"),
            gemini_dir: home.join(".gemini"),
            pi_dir: home.join(".pi").join("agent"),
            zcode_dir: home.join(".zcode"),
            qoder_dir,
            workbuddy_dir,
            backup_dir: backup_dir.into(),
            gateway_base_url: trim_url(&gateway_base_url.into()),
            api_key: api_key.into(),
        }
    }

    /// Respects the agents' config directory environment variables on this machine.
    pub fn with_env_overrides(
        home_dir: impl AsRef<Path>,
        backup_dir: impl Into<PathBuf>,
        gateway_base_url: impl Into<String>,
        api_key: impl Into<String>,
    ) -> Self {
        let home = home_dir.as_ref();
        let mut context = Self::new(home, backup_dir, gateway_base_url, api_key);
        if let Some(dir) = non_empty_env("CLAUDE_CONFIG_DIR") {
            context.claude_dir = PathBuf::from(dir);
        }
        if let Some(dir) = non_empty_env("CODEX_HOME") {
            context.codex_dir = PathBuf::from(dir);
        }
        if let Some(dir) = env_dir("PI_CODING_AGENT_DIR", home) {
            context.pi_dir = dir;
        }
        if let Some(dir) =
            env_dir("QODER_CONFIG_DIR", home).or_else(|| env_dir("QODERCN_CONFIG_DIR", home))
        {
            context.qoder_dir = dir;
        }
        if let Some(dir) = env_dir("WORKBUDDY_CONFIG_DIR", home) {
            context.workbuddy_dir = dir;
        }
        context
    }
}

fn env_dir(name: &str, home: &Path) -> Option<PathBuf> {
    let raw = std::env::var(name).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed == "~" {
        return Some(home.to_path_buf());
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        return Some(home.join(rest));
    }
    let path = PathBuf::from(trimmed);
    path.is_absolute().then_some(path)
}

/// One model AgentX exposes to connected agents, with the metadata agents show in their pickers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModel {
    pub id: String,
    #[serde(default)]
    pub context_window: Option<u64>,
    #[serde(default)]
    pub max_output: Option<u64>,
    #[serde(default)]
    pub input_types: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub reasoning_efforts: Vec<String>,
}

impl AgentModel {
    /// A model with no metadata configured; agents fall back to their own defaults.
    pub fn simple(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            context_window: None,
            max_output: None,
            input_types: Vec::new(),
            capabilities: Vec::new(),
            reasoning_efforts: Vec::new(),
        }
    }

    pub fn supports_image(&self) -> bool {
        self.input_types.iter().any(|kind| kind == "image")
    }

    pub fn has_capability(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|item| item == capability)
    }

    pub fn supports_tools(&self) -> bool {
        // 旧数据或未配置能力时默认支持工具调用
        self.capabilities.is_empty() || self.has_capability("tools")
    }

    pub fn supports_reasoning(&self) -> bool {
        self.has_capability("reasoning") || !self.reasoning_efforts.is_empty()
    }
}

pub(crate) fn ordered_models(models: &[AgentModel], selected: &str) -> Vec<AgentModel> {
    let mut out: Vec<AgentModel> = Vec::new();
    let push = |out: &mut Vec<AgentModel>, mut model: AgentModel| {
        let trimmed = model.id.trim().to_string();
        if trimmed.is_empty() || out.iter().any(|item| item.id == trimmed) {
            return;
        }
        model.id = trimmed;
        out.push(model);
    };
    for model in models {
        push(&mut out, model.clone());
    }
    let selected = selected.trim();
    if !selected.is_empty() {
        push(&mut out, AgentModel::simple(selected));
    }
    out
}

/// Selected model first, then the rest in the given order (for agents that encode
/// the active model by position, such as ZCode and WorkBuddy).
pub(crate) fn ordered_models_selected_first(
    models: &[AgentModel],
    selected: &str,
) -> Vec<AgentModel> {
    let mut out: Vec<AgentModel> = Vec::new();
    let push = |out: &mut Vec<AgentModel>, mut model: AgentModel| {
        let trimmed = model.id.trim().to_string();
        if trimmed.is_empty() || out.iter().any(|item| item.id == trimmed) {
            return;
        }
        model.id = trimmed;
        out.push(model);
    };
    let selected = selected.trim();
    match models.iter().find(|item| item.id.trim() == selected) {
        Some(found) => push(&mut out, found.clone()),
        None => push(&mut out, AgentModel::simple(selected)),
    }
    for model in models {
        push(&mut out, model.clone());
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub detected: bool,
    pub connected: bool,
    pub config_files: Vec<String>,
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub backup_available: bool,
    pub error: Option<String>,
}

/// Lists all supported agents, including undetected ones for guidance in the UI.
pub fn list_agents(ctx: &AgentContext) -> Vec<AgentInfo> {
    AgentId::ALL
        .iter()
        .map(|id| inspect_agent(ctx, *id))
        .collect()
}

/// Points the agent at AgentX's gateway, backing up the original files first.
pub fn connect_agent(ctx: &AgentContext, id: &str, model: &str) -> Result<AgentInfo, AgentError> {
    connect_agent_with_models(ctx, id, model, &[])
}

/// Connects an agent and writes the catalog of models AgentX serves (ids only, no metadata).
pub fn connect_agent_with_models(
    ctx: &AgentContext,
    id: &str,
    model: &str,
    models: &[String],
) -> Result<AgentInfo, AgentError> {
    let catalog: Vec<AgentModel> = models
        .iter()
        .map(|item| AgentModel::simple(item.clone()))
        .collect();
    connect_agent_with_catalog(ctx, id, model, &catalog)
}

/// Connects an agent and writes the catalog of models AgentX serves, metadata included.
pub fn connect_agent_with_catalog(
    ctx: &AgentContext,
    id: &str,
    model: &str,
    models: &[AgentModel],
) -> Result<AgentInfo, AgentError> {
    let id = AgentId::parse(id).ok_or_else(|| AgentError::UnknownAgent(id.to_string()))?;
    let model = model.trim();
    if model.is_empty() || model.len() > 200 || model.chars().any(char::is_control) {
        return Err(AgentError::InvalidModel);
    }

    let files = agent_files(ctx, id);
    backup::ensure_backup(ctx, id, &files)?;
    if let Err(err) = apply_agent(ctx, id, model, models) {
        let _ = backup::restore_backup(ctx, id);
        return Err(err);
    }
    Ok(inspect_agent(ctx, id))
}

/// Restores the snapshot taken before the first AgentX connect.
pub fn disconnect_agent(ctx: &AgentContext, id: &str) -> Result<AgentInfo, AgentError> {
    let id = AgentId::parse(id).ok_or_else(|| AgentError::UnknownAgent(id.to_string()))?;
    backup::restore_backup(ctx, id)?;
    Ok(inspect_agent(ctx, id))
}

pub fn home_dir() -> PathBuf {
    default_home_dir().unwrap_or_else(|| PathBuf::from("."))
}

pub(crate) fn trim_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn inspect_agent(ctx: &AgentContext, id: AgentId) -> AgentInfo {
    let result = match id {
        AgentId::ClaudeCode => claude::inspect(ctx),
        AgentId::Codex => codex::inspect(ctx),
        AgentId::GeminiCli => gemini::inspect(ctx),
        AgentId::Pi => pi::inspect(ctx),
        AgentId::ZCode => zcode::inspect(ctx),
        AgentId::Qoder => qoder::inspect(ctx),
        AgentId::WorkBuddy => workbuddy::inspect(ctx),
    };
    match result {
        Ok(info) => info,
        Err(err) => {
            let files = agent_files(ctx, id);
            let mut info = empty_info(ctx, id, files);
            info.detected = agent_detected(ctx, id);
            info.error = Some(err.to_string());
            info
        }
    }
}

fn agent_detected(ctx: &AgentContext, id: AgentId) -> bool {
    match id {
        AgentId::ClaudeCode => {
            ctx.claude_dir.exists() || ctx.claude_dir.join("settings.json").exists()
        }
        AgentId::Codex => ctx.codex_dir.exists() || ctx.codex_dir.join("config.toml").exists(),
        AgentId::GeminiCli => {
            ctx.gemini_dir.exists()
                || ctx.gemini_dir.join("settings.json").exists()
                || ctx.gemini_dir.join(".env").exists()
        }
        AgentId::Pi => pi::detected(ctx),
        AgentId::ZCode => zcode::detected(ctx),
        AgentId::Qoder => qoder::detected(ctx),
        AgentId::WorkBuddy => workbuddy::detected(ctx),
    }
}

fn apply_agent(
    ctx: &AgentContext,
    id: AgentId,
    model: &str,
    models: &[AgentModel],
) -> Result<(), AgentError> {
    match id {
        AgentId::ClaudeCode => claude::apply(ctx, model),
        AgentId::Codex => codex::apply(ctx, model, models),
        AgentId::GeminiCli => gemini::apply(ctx, model),
        AgentId::Pi => pi::apply(ctx, model, models),
        AgentId::ZCode => zcode::apply(ctx, model, models),
        AgentId::Qoder => qoder::apply(ctx, model, models),
        AgentId::WorkBuddy => workbuddy::apply(ctx, model, models),
    }
}

pub(crate) fn agent_files(ctx: &AgentContext, id: AgentId) -> Vec<PathBuf> {
    match id {
        AgentId::ClaudeCode => vec![ctx.claude_dir.join("settings.json")],
        AgentId::Codex => codex::config_files(ctx),
        AgentId::GeminiCli => vec![
            ctx.gemini_dir.join("settings.json"),
            ctx.gemini_dir.join(".env"),
        ],
        AgentId::Pi => pi::config_files(ctx),
        AgentId::ZCode => zcode::config_files(ctx),
        AgentId::Qoder => qoder::config_files(ctx),
        AgentId::WorkBuddy => workbuddy::config_files(ctx),
    }
}

pub(crate) fn empty_info(ctx: &AgentContext, id: AgentId, files: Vec<PathBuf>) -> AgentInfo {
    AgentInfo {
        id: id.as_str().to_string(),
        name: id.name().to_string(),
        description: id.description().to_string(),
        detected: false,
        connected: false,
        config_files: files
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        base_url: None,
        model: None,
        backup_available: backup::backup_available(ctx, id),
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn test_ctx(dir: &tempfile::TempDir) -> AgentContext {
        AgentContext::new(
            dir.path().join("home"),
            dir.path().join("backups"),
            "http://127.0.0.1:3426",
            "agentx-test-key-01234567",
        )
    }

    fn write(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    #[test]
    fn claude_connect_switch_and_restore_preserve_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = test_ctx(&dir);
        let path = ctx.claude_dir.join("settings.json");
        let original = "{\n  \"theme\": \"dark\",\n  \"env\": {\n    \"ANTHROPIC_BASE_URL\": \"https://api.anthropic.com\",\n    \"CUSTOM_FLAG\": \"1\"\n  },\n  \"permissions\": {\n    \"allow\": [\"Read\"]\n  }\n}\n";
        write(&path, original);

        let info = connect_agent(&ctx, "claude-code", "gpt-4o-mini").unwrap();
        assert!(info.detected);
        assert!(info.connected);
        assert_eq!(info.model.as_deref(), Some("gpt-4o-mini"));
        assert_eq!(info.base_url.as_deref(), Some("http://127.0.0.1:3426"));
        assert!(info.backup_available);

        let document: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(document["theme"], "dark");
        assert_eq!(document["permissions"]["allow"][0], "Read");
        assert_eq!(document["env"]["CUSTOM_FLAG"], "1");
        assert_eq!(
            document["env"]["ANTHROPIC_BASE_URL"],
            "http://127.0.0.1:3426"
        );
        assert_eq!(
            document["env"]["ANTHROPIC_AUTH_TOKEN"],
            "agentx-test-key-01234567"
        );
        assert_eq!(
            document["env"]["ANTHROPIC_API_KEY"],
            "agentx-test-key-01234567"
        );
        assert_eq!(document["env"]["ANTHROPIC_MODEL"], "gpt-4o-mini");
        assert_eq!(
            document["env"]["ANTHROPIC_DEFAULT_SONNET_MODEL"],
            "gpt-4o-mini"
        );
        assert_eq!(document["model"], "gpt-4o-mini");
        assert_eq!(
            document
                .get("env")
                .unwrap()
                .as_object()
                .unwrap()
                .get("CUSTOM_FLAG")
                .unwrap(),
            "1"
        );

        let switched = connect_agent(&ctx, "claude-code", "deepseek-chat").unwrap();
        assert_eq!(switched.model.as_deref(), Some("deepseek-chat"));
        let document: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(document["model"], "deepseek-chat");
        assert_eq!(document["env"]["ANTHROPIC_MODEL"], "deepseek-chat");

        let restored = disconnect_agent(&ctx, "claude-code").unwrap();
        assert!(!restored.connected);
        assert!(!restored.backup_available);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn codex_connects_preserves_toml_comments_and_restores() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = test_ctx(&dir);
        let path = ctx.codex_dir.join("config.toml");
        let catalog_path = ctx.codex_dir.join("agentx-models.json");
        let original = "# my codex settings\nmodel = \"gpt-5\"\nmodel_provider = \"openai\"\nmodel_catalog_json = \"magpie-models.json\"\napproval_policy = \"on-request\"\n\n[model_providers.openai]\nname = \"OpenAI\"\nbase_url = \"https://api.openai.com/v1\"\n";
        write(&path, original);
        let other_catalog = ctx.codex_dir.join("magpie-models.json");
        write(&other_catalog, "{\"models\":[]}\n");
        let models = vec![
            "alias-model".to_string(),
            "deepseek-chat".to_string(),
            "deepseek-chat".to_string(),
        ];

        let info = connect_agent_with_models(&ctx, "codex", "alias-model", &models).unwrap();
        assert!(info.detected);
        assert!(info.connected);
        assert_eq!(info.model.as_deref(), Some("alias-model"));
        assert_eq!(info.base_url.as_deref(), Some("http://127.0.0.1:3426/v1"));
        assert_eq!(info.config_files.len(), 2);
        assert!(info.config_files[1].ends_with("agentx-models.json"));

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("# my codex settings"));
        assert!(text.contains("approval_policy = \"on-request\""));
        assert!(text.contains("[model_providers.openai]"));
        let parsed: toml_edit::DocumentMut = text.parse().unwrap();
        assert_eq!(parsed["model_provider"].as_str(), Some("agentx"));
        assert_eq!(parsed["model"].as_str(), Some("alias-model"));
        assert!(parsed["model_catalog_json"]
            .as_str()
            .unwrap()
            .ends_with("agentx-models.json"));
        let provider = parsed["model_providers"]["agentx"].as_table().unwrap();
        assert_eq!(provider["name"].as_str(), Some("AgentX"));
        assert_eq!(
            provider["base_url"].as_str(),
            Some("http://127.0.0.1:3426/v1")
        );
        assert_eq!(provider["wire_api"].as_str(), Some("responses"));
        assert_eq!(
            provider["experimental_bearer_token"].as_str(),
            Some("agentx-test-key-01234567")
        );

        let catalog: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&catalog_path).unwrap()).unwrap();
        let entries = catalog["models"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["slug"], "alias-model");
        assert_eq!(entries[0]["display_name"], "alias-model");
        assert_eq!(entries[0]["priority"], 1);
        assert_eq!(entries[1]["slug"], "deepseek-chat");
        assert_eq!(entries[1]["priority"], 2);
        for entry in entries {
            assert!(entry["base_instructions"]
                .as_str()
                .is_some_and(|text| !text.is_empty()));
            assert_eq!(entry["shell_type"], "unified_exec");
            assert_eq!(entry["visibility"], "list");
            assert_eq!(entry["supported_in_api"], true);
            assert_eq!(entry["support_verbosity"], false);
            assert_eq!(entry["truncation_policy"]["mode"], "tokens");
            assert_eq!(entry["truncation_policy"]["limit"], 10000);
            assert!(entry["experimental_supported_tools"].is_array());
            assert!(entry["supported_reasoning_levels"]
                .as_array()
                .is_some_and(|levels| !levels.is_empty()));
            assert_eq!(entry["effective_context_window_percent"], 95);
        }
        assert_eq!(
            fs::read_to_string(&other_catalog).unwrap(),
            "{\"models\":[]}\n"
        );

        // Switching models rewrites the catalog keeps the original backup.
        let switched = connect_agent_with_models(&ctx, "codex", "deepseek-chat", &models).unwrap();
        assert_eq!(switched.model.as_deref(), Some("deepseek-chat"));
        assert!(switched.backup_available);
        let catalog: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&catalog_path).unwrap()).unwrap();
        assert_eq!(catalog["models"].as_array().unwrap().len(), 2);

        let restored = disconnect_agent(&ctx, "codex").unwrap();
        assert!(!restored.connected);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert!(!catalog_path.exists());
        assert_eq!(
            fs::read_to_string(&other_catalog).unwrap(),
            "{\"models\":[]}\n"
        );
    }

    #[test]
    fn gemini_updates_env_and_settings_and_restores_both() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = test_ctx(&dir);
        let settings = ctx.gemini_dir.join("settings.json");
        let env_path = ctx.gemini_dir.join(".env");
        let original_settings = "{\n  \"security\": {\"auth\": {\"selectedType\": \"oauth-personal\"}},\n  \"model\": {\"name\": \"gemini-2.5-pro\"},\n  \"ui\": {\"theme\": \"Dracula\"}\n}\n";
        let original_env = "# mine\nGEMINI_API_KEY=old-key\nGOOGLE_CLOUD_PROJECT=p\n";
        write(&settings, original_settings);
        write(&env_path, original_env);

        let info = connect_agent(&ctx, "gemini-cli", "alias-model").unwrap();
        assert!(info.detected);
        assert!(info.connected);
        assert_eq!(info.model.as_deref(), Some("alias-model"));
        assert_eq!(info.base_url.as_deref(), Some("http://127.0.0.1:3426"));

        let settings_json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(
            settings_json["security"]["auth"]["selectedType"],
            "gemini-api-key"
        );
        assert_eq!(settings_json["model"]["name"], "alias-model");
        assert_eq!(settings_json["ui"]["theme"], "Dracula");

        let env_text = fs::read_to_string(&env_path).unwrap();
        assert!(env_text.contains("# mine"));
        assert!(env_text.contains("GOOGLE_CLOUD_PROJECT=p"));
        assert!(env_text.contains("GOOGLE_GEMINI_BASE_URL=http://127.0.0.1:3426"));
        assert!(env_text.contains("GEMINI_API_KEY=agentx-test-key-01234567"));
        assert!(!env_text.contains("old-key"));

        let restored = disconnect_agent(&ctx, "gemini-cli").unwrap();
        assert!(!restored.connected);
        assert_eq!(fs::read_to_string(&settings).unwrap(), original_settings);
        assert_eq!(fs::read_to_string(&env_path).unwrap(), original_env);
    }

    #[test]
    fn pi_connects_sets_default_and_restores() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = test_ctx(&dir);
        let settings = ctx.pi_dir.join("settings.json");
        let models_path = ctx.pi_dir.join("models.json");
        let original_settings = "{\"defaultProvider\":\"openai\",\"defaultModel\":\"gpt-5\",\"theme\":\"dark\",\"enabledModels\":[\"openai/*\"]}\n";
        let original_models = "{\"providers\":{\"openai\":{\"name\":\"OpenAI\",\"baseUrl\":\"https://api.openai.com/v1\",\"api\":\"openai-completions\",\"models\":[{\"id\":\"gpt-5\"}]}}}\n";
        write(&settings, original_settings);
        write(&models_path, original_models);
        let models = vec!["alias-model".to_string(), "deepseek-chat".to_string()];

        let info = connect_agent_with_models(&ctx, "pi", "alias-model", &models).unwrap();
        assert!(info.detected && info.connected && info.backup_available);
        assert_eq!(info.model.as_deref(), Some("alias-model"));
        assert_eq!(info.base_url.as_deref(), Some("http://127.0.0.1:3426/v1"));

        let models_json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&models_path).unwrap()).unwrap();
        assert_eq!(
            models_json["providers"]["agentx"]["baseUrl"],
            "http://127.0.0.1:3426/v1"
        );
        assert_eq!(
            models_json["providers"]["agentx"]["api"],
            "openai-completions"
        );
        assert_eq!(
            models_json["providers"]["agentx"]["apiKey"],
            "agentx-test-key-01234567"
        );
        assert_eq!(
            models_json["providers"]["agentx"]["models"][0]["id"],
            "alias-model"
        );
        assert_eq!(
            models_json["providers"]["agentx"]["models"][1]["id"],
            "deepseek-chat"
        );
        assert_eq!(models_json["providers"]["openai"]["name"], "OpenAI");

        let settings_json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(settings_json["defaultProvider"], "agentx");
        assert_eq!(settings_json["defaultModel"], "alias-model");
        assert_eq!(settings_json["theme"], "dark");
        assert_eq!(settings_json["enabledModels"][0], "openai/*");
        assert_eq!(settings_json["enabledModels"][1], "agentx/alias-model");

        let switched = connect_agent_with_models(&ctx, "pi", "deepseek-chat", &models).unwrap();
        assert_eq!(switched.model.as_deref(), Some("deepseek-chat"));
        let models_json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&models_path).unwrap()).unwrap();
        // 切换模型不再改变模型目录顺序，仍按传入的供应商顺序排列
        assert_eq!(
            models_json["providers"]["agentx"]["models"][0]["id"],
            "alias-model"
        );
        assert_eq!(
            models_json["providers"]["agentx"]["models"][1]["id"],
            "deepseek-chat"
        );

        let restored = disconnect_agent(&ctx, "pi").unwrap();
        assert!(!restored.connected);
        assert_eq!(fs::read_to_string(&settings).unwrap(), original_settings);
        assert_eq!(fs::read_to_string(&models_path).unwrap(), original_models);
    }

    #[test]
    fn qoder_connects_writes_provider_and_restores() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = test_ctx(&dir);
        let settings = ctx.qoder_dir.join("settings.json");
        let original = "{\"providers\":{\"deepseek\":{\"displayName\":\"DeepSeek\"}},\"model\":{\"name\":\"deepseek-chat\",\"reasoningEffort\":\"high\"},\"ui\":{\"theme\":\"dark\"}}\n";
        write(&settings, original);
        let models = vec!["alias-model".to_string(), "deepseek-chat".to_string()];

        let info = connect_agent_with_models(&ctx, "qoder", "alias-model", &models).unwrap();
        assert!(info.detected && info.connected && info.backup_available);
        assert_eq!(info.model.as_deref(), Some("alias-model"));
        assert_eq!(info.base_url.as_deref(), Some("http://127.0.0.1:3426/v1"));

        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(json["providers"]["deepseek"]["displayName"], "DeepSeek");
        assert_eq!(json["providers"]["agentx"]["protocol"], "openai");
        assert_eq!(
            json["providers"]["agentx"]["baseUrl"],
            "http://127.0.0.1:3426/v1"
        );
        assert_eq!(
            json["providers"]["agentx"]["apiKey"],
            "agentx-test-key-01234567"
        );
        assert_eq!(json["providers"]["agentx"]["model"], "alias-model");
        assert_eq!(
            json["providers"]["agentx"]["models"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(json["model"]["name"], "agentx/alias-model");
        assert_eq!(json["model"]["reasoningEffort"], "high");
        assert_eq!(json["ui"]["theme"], "dark");

        let switched = connect_agent_with_models(&ctx, "qoder", "deepseek-chat", &models).unwrap();
        assert_eq!(switched.model.as_deref(), Some("deepseek-chat"));
        let restored = disconnect_agent(&ctx, "qoder").unwrap();
        assert!(!restored.connected);
        assert_eq!(fs::read_to_string(&settings).unwrap(), original);
    }

    #[test]
    fn qoder_writes_reasoning_and_context_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = test_ctx(&dir);
        let models = vec![AgentModel {
            id: "qingxiang/gpt-6.2-sol".to_string(),
            context_window: Some(922_000),
            max_output: Some(128_000),
            input_types: vec!["text".to_string(), "image".to_string()],
            capabilities: vec!["tools".to_string(), "reasoning".to_string()],
            reasoning_efforts: vec![
                "off".to_string(),
                "low".to_string(),
                "medium".to_string(),
                "high".to_string(),
                "max".to_string(),
            ],
        }];
        let info =
            connect_agent_with_catalog(&ctx, "qoder", "qingxiang/gpt-6.2-sol", &models).unwrap();
        assert!(info.connected);
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(ctx.qoder_dir.join("settings.json")).unwrap())
                .unwrap();
        let entry = &json["providers"]["agentx"]["models"][0];
        assert_eq!(entry["model"], "qingxiang/gpt-6.2-sol");
        assert_eq!(entry["contextWindow"], 922_000);
        assert_eq!(entry["maxOutputTokens"], 128_000);
        assert_eq!(entry["capabilities"]["tools"], true);
        assert_eq!(entry["capabilities"]["vision"], true);
        assert_eq!(entry["capabilities"]["thinking"]["supportsEffort"], true);
        assert_eq!(
            entry["capabilities"]["thinking"]["supportedEffortLevels"],
            serde_json::json!(["low", "medium", "high", "max"])
        );
        assert_eq!(
            entry["capabilities"]["thinking"]["requiresBudgetForEnabled"],
            false
        );
    }

    #[test]
    fn zcode_writes_both_configs_and_restores() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = test_ctx(&dir);
        let config = ctx.zcode_dir.join("v2").join("config.json");
        let provider_config = ctx.zcode_dir.join("v2").join("provider_config.json");
        let original =
            "{\"provider\":{\"openai\":{\"kind\":\"openai\",\"options\":{\"apiKey\":\"k\"}}}}\n";
        write(&config, original);
        let models = vec!["alias-model".to_string(), "deepseek-chat".to_string()];

        let info = connect_agent_with_models(&ctx, "zcode", "alias-model", &models).unwrap();
        assert!(info.detected && info.connected && info.backup_available);
        assert_eq!(info.config_files.len(), 2);
        assert_eq!(info.model.as_deref(), Some("alias-model"));
        assert_eq!(info.base_url.as_deref(), Some("http://127.0.0.1:3426"));

        let config_json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(config_json["provider"]["openai"]["kind"], "openai");
        assert_eq!(config_json["provider"]["agentx"]["kind"], "anthropic");
        assert_eq!(
            config_json["provider"]["agentx"]["options"]["baseURL"],
            "http://127.0.0.1:3426"
        );
        let config_models = config_json["provider"]["agentx"]["models"]
            .as_object()
            .unwrap();
        assert_eq!(
            config_models.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["alias-model", "deepseek-chat"]
        );

        let rules_json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&provider_config).unwrap()).unwrap();
        assert_eq!(rules_json["schemaVersion"], 1);
        let provider_rules = rules_json["config"]["providerConfigRules"]["providerRules"]
            .as_array()
            .unwrap();
        assert_eq!(provider_rules[0]["providerId"], "agentx");
        assert_eq!(
            provider_rules[0]["config"]["api"]["type"],
            "anthropic-messages"
        );
        assert_eq!(
            provider_rules[0]["config"]["api"]["baseUrl"],
            "http://127.0.0.1:3426"
        );
        assert_eq!(provider_rules[0]["config"]["modelOrder"][0], "alias-model");
        let model_rules = rules_json["config"]["modelConfigRules"]["providerModelRules"]
            .as_array()
            .unwrap();
        assert_eq!(model_rules.len(), 2);
        assert_eq!(model_rules[0]["modelId"], "alias-model");

        let switched = connect_agent_with_models(&ctx, "zcode", "deepseek-chat", &models).unwrap();
        assert_eq!(switched.model.as_deref(), Some("deepseek-chat"));
        let rules_json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&provider_config).unwrap()).unwrap();
        // ZCode 用顺序表示当前模型：选中的模型排在首位
        assert_eq!(
            rules_json["config"]["providerConfigRules"]["providerRules"][0]["config"]["modelOrder"]
                [0],
            "deepseek-chat"
        );

        let restored = disconnect_agent(&ctx, "zcode").unwrap();
        assert!(!restored.connected);
        assert_eq!(fs::read_to_string(&config).unwrap(), original);
        assert!(!provider_config.exists());
    }

    #[test]
    fn workbuddy_preserves_other_models_and_restores() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = test_ctx(&dir);
        let path = ctx.workbuddy_dir.join("models.json");
        let original = "[{\"id\":\"local/llama\",\"name\":\"Llama\",\"vendor\":\"local\",\"apiKey\":\"local-key\",\"url\":\"http://localhost:11434/v1/chat/completions\"}]\n";
        write(&path, original);
        let models = vec!["alias-model".to_string(), "deepseek-chat".to_string()];

        let info = connect_agent_with_models(&ctx, "workbuddy", "alias-model", &models).unwrap();
        assert!(info.detected && info.connected && info.backup_available);
        assert_eq!(info.model.as_deref(), Some("alias-model"));
        assert_eq!(
            info.base_url.as_deref(),
            Some("http://127.0.0.1:3426/v1/chat/completions")
        );

        let entries: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let list = entries.as_array().unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0]["id"], "local/llama");
        assert_eq!(list[1]["id"], "alias-model");
        assert_eq!(list[1]["vendor"], "agentx");
        assert_eq!(list[1]["url"], "http://127.0.0.1:3426/v1/chat/completions");
        assert_eq!(list[1]["supportsToolCall"], true);
        assert_eq!(list[1]["maxInputTokens"], 128000);
        assert_eq!(list[2]["id"], "deepseek-chat");

        let switched =
            connect_agent_with_models(&ctx, "workbuddy", "deepseek-chat", &models).unwrap();
        assert_eq!(switched.model.as_deref(), Some("deepseek-chat"));
        let entries: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let list = entries.as_array().unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0]["id"], "local/llama");
        // WorkBuddy 用首个 AgentX 条目表示当前模型：选中的模型排在首位
        assert_eq!(list[1]["id"], "deepseek-chat");
        assert_eq!(list[2]["id"], "alias-model");

        let restored = disconnect_agent(&ctx, "workbuddy").unwrap();
        assert!(!restored.connected);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);

        let original_object = "{\n  \"version\": 1,\n  \"models\": [],\n  \"availableModels\": [\"local/llama\"]\n}\n";
        write(&path, original_object);
        let info = connect_agent_with_models(&ctx, "workbuddy", "alias-model", &models).unwrap();
        assert!(info.connected);
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(json["version"], 1);
        assert_eq!(json["models"].as_array().unwrap().len(), 2);
        assert_eq!(
            json["availableModels"],
            serde_json::json!(["local/llama", "alias-model", "deepseek-chat"])
        );
        let restored = disconnect_agent(&ctx, "workbuddy").unwrap();
        assert!(!restored.connected);
        assert_eq!(fs::read_to_string(&path).unwrap(), original_object);
    }

    #[test]
    fn qoder_cn_directory_is_detected_and_all_agents_are_listed() {
        let dir = tempfile::tempdir().unwrap();
        let qoder_settings = dir.path().join(".qoder-cn").join("settings.json");
        write(&qoder_settings, "{\"providers\":{}}\n");
        let ctx = AgentContext::new(
            dir.path(),
            dir.path().join("backups"),
            "http://127.0.0.1:3426/",
            "agentx-test-key-01234567",
        );
        assert_eq!(ctx.qoder_dir, dir.path().join(".qoder-cn"));
        let agents = list_agents(&ctx);
        assert_eq!(agents.len(), AgentId::ALL.len());
        let qoder = agents.iter().find(|item| item.id == "qoder").unwrap();
        assert!(qoder.detected);
        assert!(qoder.config_files[0].contains(".qoder-cn"));
        let info = connect_agent(&ctx, "qoder", "alias-model").unwrap();
        assert!(info.connected);
        assert_eq!(ctx.qoder_dir.join("settings.json"), qoder_settings);
    }

    #[test]
    fn malformed_config_is_reported_and_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = test_ctx(&dir);
        let path = ctx.claude_dir.join("settings.json");
        write(&path, "{ not valid json");
        let info = list_agents(&ctx)
            .into_iter()
            .find(|item| item.id == "claude-code")
            .unwrap();
        assert!(info.detected);
        assert!(info.error.is_some());
        assert!(connect_agent(&ctx, "claude-code", "m").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ not valid json");
        assert!(!backup::backup_available(&ctx, AgentId::ClaudeCode));
    }

    #[test]
    fn invalid_models_and_unknown_agents_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = test_ctx(&dir);
        assert!(matches!(
            connect_agent(&ctx, "claude-code", "   "),
            Err(AgentError::InvalidModel)
        ));
        assert!(matches!(
            connect_agent(&ctx, "missing", "m"),
            Err(AgentError::UnknownAgent(_))
        ));
        assert!(matches!(
            disconnect_agent(&ctx, "codex"),
            Err(AgentError::NoBackup)
        ));
    }
}
