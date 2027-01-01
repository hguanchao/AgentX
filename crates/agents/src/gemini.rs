use std::path::PathBuf;

use crate::env_file;
use crate::fsutil::{read_optional, write_atomic};
use crate::json_file;
use crate::{empty_info, trim_url, AgentContext, AgentError, AgentId, AgentInfo};

fn settings_path(ctx: &AgentContext) -> PathBuf {
    ctx.gemini_dir.join("settings.json")
}

fn env_path(ctx: &AgentContext) -> PathBuf {
    ctx.gemini_dir.join(".env")
}

pub(crate) fn inspect(ctx: &AgentContext) -> Result<AgentInfo, AgentError> {
    let settings = settings_path(ctx);
    let env = env_path(ctx);
    let mut info = empty_info(ctx, AgentId::GeminiCli, vec![settings.clone(), env.clone()]);
    let detected = ctx.gemini_dir.exists() || settings.exists() || env.exists();
    info.detected = detected;
    if !detected {
        return Ok(info);
    }

    let object = json_file::read_object(&settings, "Gemini CLI settings.json")?;
    let env_text = read_optional(&env)?.unwrap_or_default();
    let base_url = env_file::get_value(&env_text, "GOOGLE_GEMINI_BASE_URL");
    let env_key = env_file::get_value(&env_text, "GEMINI_API_KEY");
    let auth_type = json_file::get_str(&object, &["security", "auth", "selectedType"]);
    info.model = json_file::get_str(&object, &["model", "name"]);
    info.connected = base_url
        .as_deref()
        .is_some_and(|value| trim_url(value) == ctx.gateway_base_url)
        && env_key
            .as_deref()
            .is_some_and(|value| ctx.owns_api_key(AgentId::GeminiCli, value))
        && auth_type.as_deref() == Some("gemini-api-key");
    info.base_url = base_url;
    Ok(info)
}

pub(crate) fn apply(ctx: &AgentContext, model: &str) -> Result<(), AgentError> {
    let settings = settings_path(ctx);
    let env = env_path(ctx);

    let mut object = json_file::read_object(&settings, "Gemini CLI settings.json")?;
    json_file::set_str(
        &mut object,
        &["security", "auth", "selectedType"],
        "gemini-api-key".to_string(),
    )?;
    json_file::set_str(&mut object, &["model", "name"], model.to_string())?;
    let settings_content = json_file::serialize_object(&object)?;

    let current_env = read_optional(&env)?.unwrap_or_default();
    let mut next_env = env_file::set_value(
        &current_env,
        "GOOGLE_GEMINI_BASE_URL",
        &ctx.gateway_base_url,
    );
    let api_key = ctx.api_key_for(AgentId::GeminiCli);
    next_env = env_file::set_value(&next_env, "GEMINI_API_KEY", &api_key);

    // Address/key go first, then the settings that select them (same ordering as
    // Gemini CLI expects); the backup wrapper restores both if either write fails.
    write_atomic(&env, &next_env)?;
    write_atomic(&settings, &settings_content)
}
