use std::path::PathBuf;

use crate::json_file;
use crate::mcp;
use crate::{empty_info, trim_url, AgentContext, AgentError, AgentId, AgentInfo, AgentModel};

/// Claude Code asks an unknown model for at most 32K output unless told; it caps
/// the value at 128K for such models.
const CLAUDE_MAX_OUTPUT_TOKENS: u64 = 128_000;

const CLAUDE_MODEL_ENV_KEYS: [&str; 7] = [
    "ANTHROPIC_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "CLAUDE_CODE_SUBAGENT_MODEL",
    "ANTHROPIC_DEFAULT_FABLE_MODEL",
];

fn settings_path(ctx: &AgentContext) -> PathBuf {
    ctx.claude_dir.join("settings.json")
}

pub(crate) fn inspect(ctx: &AgentContext) -> Result<AgentInfo, AgentError> {
    let path = settings_path(ctx);
    let mut info = empty_info(
        ctx,
        AgentId::ClaudeCode,
        vec![path.clone(), mcp::claude_mcp_path(ctx)],
    );
    let detected = ctx.claude_dir.exists() || path.exists();
    info.detected = detected;
    if !detected {
        return Ok(info);
    }

    let object = json_file::read_object(&path, "Claude Code settings.json")?;
    let base_url = json_file::get_str(&object, &["env", "ANTHROPIC_BASE_URL"]);
    let token = json_file::get_str(&object, &["env", "ANTHROPIC_AUTH_TOKEN"])
        .or_else(|| json_file::get_str(&object, &["env", "ANTHROPIC_API_KEY"]));
    info.model = json_file::get_str(&object, &["model"])
        .or_else(|| json_file::get_str(&object, &["env", "ANTHROPIC_MODEL"]));
    info.connected = base_url
        .as_deref()
        .is_some_and(|value| trim_url(value) == ctx.gateway_base_url)
        && token
            .as_deref()
            .is_some_and(|value| ctx.owns_api_key(AgentId::ClaudeCode, value));
    info.base_url = base_url;
    Ok(info)
}

pub(crate) fn apply(
    ctx: &AgentContext,
    model: &str,
    models: &[AgentModel],
) -> Result<(), AgentError> {
    let path = settings_path(ctx);
    let mut object = json_file::read_object(&path, "Claude Code settings.json")?;
    json_file::set_str(
        &mut object,
        &["env", "ANTHROPIC_BASE_URL"],
        ctx.gateway_base_url.clone(),
    )?;
    json_file::set_str(
        &mut object,
        &["env", "ANTHROPIC_AUTH_TOKEN"],
        ctx.api_key_for(AgentId::ClaudeCode),
    )?;
    json_file::set_str(
        &mut object,
        &["env", "ANTHROPIC_API_KEY"],
        ctx.api_key_for(AgentId::ClaudeCode),
    )?;
    for key in CLAUDE_MODEL_ENV_KEYS {
        json_file::set_str(&mut object, &["env", key], model.to_string())?;
    }
    json_file::set_str(&mut object, &["model"], model.to_string())?;
    let meta = models.iter().find(|item| item.id.trim() == model.trim());
    match meta.and_then(|item| item.context_window).filter(|value| *value > 0) {
        Some(context) => json_file::set_str(
            &mut object,
            &["env", "CLAUDE_CODE_MAX_CONTEXT_TOKENS"],
            context.to_string(),
        )?,
        None => json_file::remove_str(&mut object, &["env", "CLAUDE_CODE_MAX_CONTEXT_TOKENS"]),
    }
    match meta.and_then(|item| item.max_output).filter(|value| *value > 0) {
        Some(output) => {
            let bounded = match meta
                .and_then(|item| item.context_window)
                .filter(|value| *value > 0)
            {
                Some(context) => output.min(context),
                None => output,
            }
            .min(CLAUDE_MAX_OUTPUT_TOKENS);
            json_file::set_str(
                &mut object,
                &["env", "CLAUDE_CODE_MAX_OUTPUT_TOKENS"],
                bounded.to_string(),
            )?;
        }
        None => json_file::remove_str(&mut object, &["env", "CLAUDE_CODE_MAX_OUTPUT_TOKENS"]),
    }
    json_file::write_object(&path, &object)
}
