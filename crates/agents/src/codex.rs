use std::path::PathBuf;

use serde::Serialize;
use toml_edit::{value, DocumentMut, Item, Table};

use crate::fsutil::{read_optional, write_atomic};
use crate::{
    effective_reasoning_efforts, effort_matches, empty_info, trim_url, AgentContext, AgentError,
    AgentId, AgentInfo, AgentModel,
};

const PROVIDER_ID: &str = "agentx";
const PROVIDER_NAME: &str = "AgentX";
const CATALOG_FILE: &str = "agentx-models.json";

const BASE_INSTRUCTIONS: &str = "You are a coding agent running in Codex through the AgentX local gateway. Work directly in the user's workspace, inspect the repository before editing, follow existing conventions, and keep changes focused on the request. Use the available tools to read files, search, run commands, and apply patches. Do not invent files, APIs, command output, or test results. Verify changes with relevant tests or checks when practical, confirm before destructive or irreversible actions, and protect secrets. When finished, report a concise summary of what changed and anything still unresolved.";

#[derive(Serialize)]
struct ModelCatalog {
    models: Vec<CatalogModel>,
}

#[derive(Serialize)]
struct CatalogModel {
    slug: String,
    display_name: String,
    description: String,
    base_instructions: &'static str,
    default_reasoning_level: Option<String>,
    supported_reasoning_levels: Vec<ReasoningLevel>,
    shell_type: &'static str,
    visibility: &'static str,
    supported_in_api: bool,
    priority: usize,
    support_verbosity: bool,
    apply_patch_tool_type: &'static str,
    truncation_policy: TruncationPolicy,
    experimental_supported_tools: Vec<String>,
    input_modalities: Vec<&'static str>,
    context_window: u32,
    effective_context_window_percent: u8,
    service_tiers: Vec<String>,
    supports_search_tool: bool,
    supports_parallel_tool_calls: bool,
    supports_reasoning_summaries: bool,
}

#[derive(Serialize)]
struct ReasoningLevel {
    effort: &'static str,
    description: &'static str,
}

#[derive(Serialize)]
struct TruncationPolicy {
    mode: &'static str,
    limit: u32,
}

fn config_path(ctx: &AgentContext) -> PathBuf {
    ctx.codex_dir.join("config.toml")
}

fn catalog_path(ctx: &AgentContext) -> PathBuf {
    ctx.codex_dir.join(CATALOG_FILE)
}

pub(crate) fn config_files(ctx: &AgentContext) -> Vec<PathBuf> {
    vec![config_path(ctx), catalog_path(ctx)]
}

fn catalog_ref(ctx: &AgentContext) -> String {
    if cfg!(windows) {
        CATALOG_FILE.to_string()
    } else {
        catalog_path(ctx).to_string_lossy().replace('\\', "/")
    }
}

const REASONING_LEVELS: [(&str, &str); 5] = [
    ("low", "Quick responses with lighter reasoning"),
    ("medium", "Balanced reasoning for everyday coding tasks"),
    ("high", "Deeper reasoning for complex tasks"),
    ("xhigh", "Extra-high reasoning for harder problems"),
    ("max", "Maximum reasoning effort for the hardest problems"),
];

fn reasoning_levels(model: &AgentModel) -> Vec<ReasoningLevel> {
    let efforts = effective_reasoning_efforts(model);
    REASONING_LEVELS
        .iter()
        .copied()
        .filter(|(effort, _)| efforts.iter().any(|value| effort_matches(value, effort)))
        .map(|(effort, description)| ReasoningLevel {
            effort,
            description,
        })
        .collect()
}

fn effort_names(model: &AgentModel) -> Vec<&'static str> {
    let efforts = effective_reasoning_efforts(model);
    REASONING_LEVELS
        .iter()
        .copied()
        .filter(|(effort, _)| efforts.iter().any(|value| effort_matches(value, effort)))
        .map(|(effort, _)| effort)
        .collect()
}

fn default_effort<'a>(levels: &'a [&'a str]) -> Option<&'a str> {
    ["medium", "high"]
        .into_iter()
        .find(|wanted| levels.iter().any(|level| level == wanted))
        .or_else(|| levels.first().copied())
}

fn build_catalog(models: &[AgentModel], selected: &str) -> ModelCatalog {
    let mut ordered: Vec<AgentModel> = Vec::new();
    for model in models {
        let id = model.id.trim();
        if id.is_empty() || ordered.iter().any(|item| item.id == id) {
            continue;
        }
        let mut normalized = model.clone();
        normalized.id = id.to_string();
        ordered.push(normalized);
    }
    let selected = selected.trim();
    if !ordered.iter().any(|item| item.id == selected) {
        ordered.push(AgentModel::simple(selected));
    }

    let models = ordered
        .iter()
        .enumerate()
        .map(|(index, model)| {
            let levels = reasoning_levels(model);
            let level_names: Vec<&str> = levels.iter().map(|level| level.effort).collect();
            let default_reasoning_level =
                default_effort(&level_names).map(|level| level.to_string());
            let has_reasoning = !levels.is_empty();
            let context_window =
                model.context_window.unwrap_or(128_000).min(u32::MAX as u64) as u32;
            let mut input_modalities = vec!["text"];
            if model.supports_image() {
                input_modalities.push("image");
            }
            CatalogModel {
                slug: model.id.clone(),
                display_name: model.id.clone(),
                description: "Model served through the AgentX local gateway".to_string(),
                base_instructions: BASE_INSTRUCTIONS,
                default_reasoning_level,
                supported_reasoning_levels: levels,
                shell_type: "unified_exec",
                visibility: "list",
                supported_in_api: true,
                priority: index + 1,
                support_verbosity: false,
                apply_patch_tool_type: "freeform",
                truncation_policy: TruncationPolicy {
                    mode: "tokens",
                    limit: 10_000,
                },
                experimental_supported_tools: Vec::new(),
                input_modalities,
                context_window,
                effective_context_window_percent: 95,
                service_tiers: Vec::new(),
                supports_search_tool: model.has_capability("web_search"),
                supports_parallel_tool_calls: true,
                supports_reasoning_summaries: has_reasoning,
            }
        })
        .collect();

    ModelCatalog { models }
}

fn parse_document(content: Option<&str>) -> Result<DocumentMut, AgentError> {
    match content {
        Some(text) => text
            .parse::<DocumentMut>()
            .map_err(|err| AgentError::config(format!("Codex config.toml 解析失败：{err}"))),
        None => Ok(DocumentMut::new()),
    }
}

/// Keeps `model_reasoning_effort` valid for the selected model after switching.
fn reconcile_effort(table: &mut Table, levels: &[&str]) {
    let Some(current) = table
        .get("model_reasoning_effort")
        .and_then(Item::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
    else {
        return;
    };
    if levels
        .iter()
        .any(|level| level.eq_ignore_ascii_case(&current))
    {
        return;
    }
    match default_effort(levels) {
        Some(level) => table["model_reasoning_effort"] = value(level),
        None => {
            table.remove("model_reasoning_effort");
        }
    }
}

fn top_str(doc: &DocumentMut, key: &str) -> Option<String> {
    doc.as_table()
        .get(key)
        .and_then(Item::as_str)
        .map(str::to_string)
}

fn provider_str(doc: &DocumentMut, provider: &str, key: &str) -> Option<String> {
    doc.as_table()
        .get("model_providers")?
        .as_table()?
        .get(provider)?
        .as_table()?
        .get(key)?
        .as_str()
        .map(str::to_string)
}

pub(crate) fn inspect(ctx: &AgentContext) -> Result<AgentInfo, AgentError> {
    let path = config_path(ctx);
    let mut info = empty_info(ctx, AgentId::Codex, config_files(ctx));
    let detected = ctx.codex_dir.exists() || path.exists();
    info.detected = detected;
    if !detected {
        return Ok(info);
    }

    let content = read_optional(&path)?;
    let doc = parse_document(content.as_deref())?;
    let provider = top_str(&doc, "model_provider").unwrap_or_default();
    let active = if provider.is_empty() {
        PROVIDER_ID
    } else {
        provider.as_str()
    };
    let base_url =
        provider_str(&doc, active, "base_url").or_else(|| top_str(&doc, "openai_base_url"));
    let token = provider_str(&doc, PROVIDER_ID, "experimental_bearer_token");
    let expected_base = format!("{}/v1", ctx.gateway_base_url);

    info.model = top_str(&doc, "model");
    info.connected = provider == PROVIDER_ID
        && base_url
            .as_deref()
            .is_some_and(|value| trim_url(value) == expected_base)
        && token
            .as_deref()
            .is_some_and(|value| ctx.owns_api_key(AgentId::Codex, value));
    info.base_url = base_url;
    Ok(info)
}

pub(crate) fn apply(
    ctx: &AgentContext,
    model: &str,
    models: &[AgentModel],
) -> Result<(), AgentError> {
    let path = config_path(ctx);
    let content = read_optional(&path)?;
    let mut doc = parse_document(content.as_deref())?;
    let active_profile = top_str(&doc, "profile");
    let levels: Vec<&'static str> = models
        .iter()
        .find(|item| item.id.trim() == model.trim())
        .map(effort_names)
        .unwrap_or_default();
    let root = doc.as_table_mut();

    root["model_provider"] = value(PROVIDER_ID);
    root["model"] = value(model);
    root["model_catalog_json"] = value(catalog_ref(ctx));
    // Even when the selected model is not in the catalog or has no reasoning
    // levels, clear or reset any stale model_reasoning_effort.
    reconcile_effort(root, &levels);

    if !root.contains_key("model_providers") {
        root.insert("model_providers", Item::Table(Table::new()));
    }
    {
        let providers = root
            .get_mut("model_providers")
            .and_then(Item::as_table_mut)
            .ok_or_else(|| AgentError::config("Codex config.toml 的 model_providers 不是表"))?;
        if !providers.contains_key(PROVIDER_ID) {
            providers.insert(PROVIDER_ID, Item::Table(Table::new()));
        }
        let table = providers
            .get_mut(PROVIDER_ID)
            .and_then(Item::as_table_mut)
            .ok_or_else(|| {
                AgentError::config("Codex config.toml 的 model_providers.agentx 不是表")
            })?;
        table["name"] = value(PROVIDER_NAME);
        table["base_url"] = value(format!("{}/v1", ctx.gateway_base_url));
        table["wire_api"] = value("responses");
        let token = ctx.api_key_for(AgentId::Codex);
        table["experimental_bearer_token"] = value(token.as_str());
    }

    // An active profile overrides top-level keys in Codex; keep it pointed at AgentX too.
    if let Some(profile_name) = active_profile {
        if let Some(profile) = root
            .get_mut("profiles")
            .and_then(Item::as_table_mut)
            .and_then(|profiles| profiles.get_mut(profile_name.as_str()))
            .and_then(Item::as_table_mut)
        {
            profile["model_provider"] = value(PROVIDER_ID);
            profile["model"] = value(model);
            reconcile_effort(profile, &levels);
        }
    }

    let catalog = build_catalog(models, model);
    let catalog_json = serde_json::to_string_pretty(&catalog)
        .map_err(|err| AgentError::config(format!("生成 Codex 模型目录失败：{err}")))?;
    write_atomic(&catalog_path(ctx), &format!("{catalog_json}\n"))?;
    write_atomic(&path, &doc.to_string())
}
