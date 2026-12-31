use std::path::PathBuf;

use serde_json::{json, Map, Value};

use crate::json_file::{read_object, write_object};
use crate::{empty_info, ordered_models, trim_url, AgentContext, AgentError, AgentId, AgentInfo};

const PROVIDER_ID: &str = "agentx";
const APP_STATUS_FILES: [&str; 3] = [
    ".qoder-app-status.json",
    ".qoder-app-canary-status.json",
    ".qoder-app-dev-status.json",
];

fn settings_path(ctx: &AgentContext) -> PathBuf {
    ctx.qoder_dir.join("settings.json")
}

pub(crate) fn config_files(ctx: &AgentContext) -> Vec<PathBuf> {
    vec![settings_path(ctx)]
}

fn has_app_status(ctx: &AgentContext) -> bool {
    APP_STATUS_FILES
        .iter()
        .any(|name| ctx.qoder_dir.join(name).is_file())
}

pub(crate) fn detected(ctx: &AgentContext) -> bool {
    let path = settings_path(ctx);
    if path.is_file() {
        let only_plugins = std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| serde_json::from_str::<Value>(&content).ok())
            .and_then(|value| value.as_object().cloned())
            .is_some_and(|object| object.len() == 1 && object.contains_key("enabledPlugins"));
        if !only_plugins || has_app_status(ctx) {
            return true;
        }
    }
    has_app_status(ctx)
}

pub(crate) fn inspect(ctx: &AgentContext) -> Result<AgentInfo, AgentError> {
    let mut info = empty_info(ctx, AgentId::Qoder, config_files(ctx));
    if !detected(ctx) {
        return Ok(info);
    }
    info.detected = true;

    let settings = read_object(&settings_path(ctx), "Qoder settings.json")?;
    let provider = settings
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get(PROVIDER_ID))
        .and_then(Value::as_object);
    let Some(provider) = provider else {
        return Ok(info);
    };

    let base_url = provider
        .get("baseUrl")
        .and_then(Value::as_str)
        .map(str::to_string);
    let api_key = provider.get("apiKey").and_then(Value::as_str);
    let model_name = settings
        .get("model")
        .and_then(Value::as_object)
        .and_then(|model| model.get("name"))
        .and_then(Value::as_str);
    let expected = format!("{}/v1", trim_url(&ctx.gateway_base_url));
    let model_reference_ok = model_name.is_some_and(|name| {
        name.strip_prefix(&format!("{PROVIDER_ID}/"))
            .is_some_and(|model| !model.is_empty())
    });

    info.connected = model_reference_ok
        && base_url
            .as_deref()
            .is_some_and(|url| trim_url(url) == expected)
        && api_key == Some(ctx.api_key.as_str());
    info.base_url = base_url;
    info.model = model_name.map(|name| {
        name.strip_prefix(&format!("{PROVIDER_ID}/"))
            .unwrap_or(name)
            .to_string()
    });
    Ok(info)
}

pub(crate) fn apply(ctx: &AgentContext, model: &str, models: &[String]) -> Result<(), AgentError> {
    let model = model.trim();
    if model.is_empty() {
        return Err(AgentError::InvalidModel);
    }
    let ids = ordered_models(models, model);
    let mut settings = read_object(&settings_path(ctx), "Qoder settings.json")?;

    let providers_value = settings
        .entry("providers".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    let providers = providers_value
        .as_object_mut()
        .ok_or_else(|| AgentError::config("Qoder settings.json 的 providers 字段必须是对象"))?;
    let model_entries: Vec<Value> = ids
        .iter()
        .map(|id| {
            json!({
                "model": id,
                "displayName": id,
                "capabilities": { "tools": true, "vision": false },
            })
        })
        .collect();
    providers.insert(
        PROVIDER_ID.to_string(),
        json!({
            "displayName": "AgentX",
            "protocol": "openai",
            "baseUrl": format!("{}/v1", trim_url(&ctx.gateway_base_url)),
            "apiKey": ctx.api_key,
            "model": model,
            "models": model_entries,
            "firstPayloadTimeoutMs": 600000,
            "streamIdleTimeoutMs": 600000,
        }),
    );

    let model_value = settings
        .entry("model".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    let model_object = model_value
        .as_object_mut()
        .ok_or_else(|| AgentError::config("Qoder settings.json 的 model 字段必须是对象"))?;
    model_object.insert(
        "name".to_string(),
        Value::String(format!("{PROVIDER_ID}/{model}")),
    );

    write_object(&settings_path(ctx), &settings)?;
    Ok(())
}
