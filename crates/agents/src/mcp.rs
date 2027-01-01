//! Automatic installation of AgentX's local MCP servers into connected agents.

use std::path::PathBuf;

use serde_json::{json, Map, Value};
use toml_edit::{value, DocumentMut, InlineTable, Item, Table};

use crate::fsutil::read_optional;
use crate::json_file::{read_object, write_object};
use crate::{trim_url, AgentContext, AgentError, AgentId};

/// All MCP servers AgentX exposes, as (server name, endpoint path).
pub(crate) const MCP_SERVERS: [(&str, &str); 3] = [
    ("agentx-vision", "/mcp/agentx/vision"),
    ("agentx-image", "/mcp/agentx/image"),
    ("agentx-web-search", "/mcp/agentx/web-search"),
];

pub(crate) const MCP_SERVER_NAMES: [&str; 3] = [
    "agentx-vision",
    "agentx-image",
    "agentx-web-search",
];

fn auth_headers(ctx: &AgentContext, id: AgentId) -> Map<String, Value> {
    let mut headers = Map::new();
    headers.insert(
        "Authorization".to_string(),
        Value::String(format!("Bearer {}", ctx.api_key_for(id))),
    );
    headers
}

fn endpoint_url(ctx: &AgentContext, path: &str) -> String {
    format!("{}{}", trim_url(&ctx.gateway_base_url), path)
}

fn json_entry_json(ctx: &AgentContext, id: AgentId, path: &str, gemini: bool) -> Value {
    let url = endpoint_url(ctx, path);
    let headers = Value::Object(auth_headers(ctx, id));
    if gemini {
        json!({ "httpUrl": url, "headers": headers })
    } else {
        json!({ "type": "http", "url": url, "headers": headers })
    }
}

fn pi_entry_json(ctx: &AgentContext, id: AgentId, path: &str) -> Value {
    let url = endpoint_url(ctx, path);
    let headers = Value::Object(auth_headers(ctx, id));
    json!({ "url": url, "headers": headers })
}

fn nested_object<'a>(
    object: &'a mut Map<String, Value>,
    path: &[&str],
    label: &str,
) -> Result<&'a mut Map<String, Value>, AgentError> {
    let mut current = object;
    for key in path {
        let entry = current
            .entry((*key).to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        current = entry.as_object_mut().ok_or_else(|| {
            AgentError::config(format!(
                "{label} 的 {} 字段必须是对象",
                path.join(".")
            ))
        })?;
    }
    Ok(current)
}

fn apply_json_file(
    path: &PathBuf,
    label: &str,
    key_path: &[&str],
    ctx: &AgentContext,
    id: AgentId,
    kind: JsonKind,
) -> Result<(), AgentError> {
    let mut object = read_object(path, label)?;
    {
        let servers = nested_object(&mut object, key_path, label)?;
        for (name, endpoint) in MCP_SERVERS {
            let entry = match kind {
                JsonKind::Standard => json_entry_json(ctx, id, endpoint, false),
                JsonKind::Gemini => json_entry_json(ctx, id, endpoint, true),
                JsonKind::Pi => pi_entry_json(ctx, id, endpoint),
            };
            servers.insert(name.to_string(), entry);
        }
    }
    write_object(path, &object)
}

#[derive(Clone, Copy)]
enum JsonKind {
    Standard,
    Gemini,
    Pi,
}

pub(crate) fn claude_mcp_path(ctx: &AgentContext) -> PathBuf {
    if ctx.claude_dir == ctx.home_dir.join(".claude") {
        ctx.home_dir.join(".claude.json")
    } else {
        ctx.claude_dir.join(".claude.json")
    }
}

pub(crate) fn codex_config_path(ctx: &AgentContext) -> PathBuf {
    ctx.codex_dir.join("config.toml")
}

pub(crate) fn gemini_settings_path(ctx: &AgentContext) -> PathBuf {
    ctx.gemini_dir.join("settings.json")
}

pub(crate) fn pi_mcp_path(ctx: &AgentContext) -> PathBuf {
    ctx.pi_dir.join("mcp.json")
}

pub(crate) fn qoder_settings_path(ctx: &AgentContext) -> PathBuf {
    ctx.qoder_dir.join("settings.json")
}

pub(crate) fn zcode_mcp_path(ctx: &AgentContext) -> PathBuf {
    ctx.zcode_dir.join("cli").join("config.json")
}

pub(crate) fn workbuddy_mcp_path(ctx: &AgentContext) -> PathBuf {
    ctx.workbuddy_dir.join("mcp.json")
}

pub(crate) fn apply(ctx: &AgentContext, id: AgentId) -> Result<(), AgentError> {
    match id {
        AgentId::ClaudeCode => apply_json_file(
            &claude_mcp_path(ctx),
            "Claude Code .claude.json",
            &["mcpServers"],
            ctx,
            id,
            JsonKind::Standard,
        ),
        AgentId::Codex => apply_codex(ctx),
        AgentId::GeminiCli => apply_json_file(
            &gemini_settings_path(ctx),
            "Gemini CLI settings.json",
            &["mcpServers"],
            ctx,
            id,
            JsonKind::Gemini,
        ),
        AgentId::Pi => apply_json_file(
            &pi_mcp_path(ctx),
            "Pi mcp.json",
            &["mcpServers"],
            ctx,
            id,
            JsonKind::Pi,
        ),
        AgentId::ZCode => apply_json_file(
            &zcode_mcp_path(ctx),
            "ZCode cli/config.json",
            &["mcp", "servers"],
            ctx,
            id,
            JsonKind::Standard,
        ),
        AgentId::Qoder => apply_json_file(
            &qoder_settings_path(ctx),
            "Qoder settings.json",
            &["mcpServers"],
            ctx,
            id,
            JsonKind::Standard,
        ),
        AgentId::WorkBuddy => apply_json_file(
            &workbuddy_mcp_path(ctx),
            "WorkBuddy mcp.json",
            &["mcpServers"],
            ctx,
            id,
            JsonKind::Standard,
        ),
    }
}

fn apply_codex(ctx: &AgentContext) -> Result<(), AgentError> {
    let path = codex_config_path(ctx);
    let content = read_optional(&path)?;
    let mut doc = match content.as_deref() {
        Some(text) => text
            .parse::<DocumentMut>()
            .map_err(|err| AgentError::config(format!("Codex config.toml 解析失败：{err}")))?,
        None => DocumentMut::new(),
    };
    let root = doc.as_table_mut();
    if !root.contains_key("mcp_servers") {
        root.insert("mcp_servers", Item::Table(Table::new()));
    }
    let servers = root
        .get_mut("mcp_servers")
        .and_then(Item::as_table_mut)
        .ok_or_else(|| AgentError::config("Codex config.toml 的 mcp_servers 不是表"))?;
    for (name, endpoint) in MCP_SERVERS {
        let mut headers = InlineTable::new();
        headers.insert(
            "Authorization",
            format!("Bearer {}", ctx.api_key_for(AgentId::Codex)).into(),
        );
        let mut table = Table::new();
        table.insert("url", value(endpoint_url(ctx, endpoint)));
        table.insert(
            "http_headers",
            Item::Value(toml_edit::Value::InlineTable(headers)),
        );
        servers.remove(name);
        servers.insert(name, Item::Table(table));
    }
    crate::fsutil::write_atomic(&path, &doc.to_string())
}

/// Whether the given agent's config already lists all AgentX MCP servers.
pub fn has_agentx_mcp(ctx: &AgentContext, id: AgentId) -> bool {
    match id {
        AgentId::ClaudeCode => json_has_servers(&claude_mcp_path(ctx), &["mcpServers"]),
        AgentId::Codex => codex_has_servers(ctx),
        AgentId::GeminiCli => json_has_servers(&gemini_settings_path(ctx), &["mcpServers"]),
        AgentId::Pi => json_has_servers(&pi_mcp_path(ctx), &["mcpServers"]),
        AgentId::ZCode => json_has_servers(&zcode_mcp_path(ctx), &["mcp", "servers"]),
        AgentId::Qoder => json_has_servers(&qoder_settings_path(ctx), &["mcpServers"]),
        AgentId::WorkBuddy => json_has_servers(&workbuddy_mcp_path(ctx), &["mcpServers"]),
    }
}

fn json_has_servers(path: &PathBuf, key_path: &[&str]) -> bool {
    let Ok(object) = read_object(path, "") else {
        return false;
    };
    let mut current = &object;
    for key in key_path {
        let Some(next) = current.get(*key).and_then(Value::as_object) else {
            return false;
        };
        current = next;
    }
    MCP_SERVER_NAMES.iter().all(|name| current.contains_key(*name))
}

fn codex_has_servers(ctx: &AgentContext) -> bool {
    let Ok(Some(content)) = read_optional(&codex_config_path(ctx)) else {
        return false;
    };
    let Ok(doc) = content.parse::<DocumentMut>() else {
        return false;
    };
    let Some(servers) = doc
        .as_table()
        .get("mcp_servers")
        .and_then(Item::as_table)
    else {
        return false;
    };
    MCP_SERVER_NAMES
        .iter()
        .all(|name| servers.contains_key(*name))
}
