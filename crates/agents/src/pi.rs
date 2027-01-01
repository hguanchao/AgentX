use std::path::PathBuf;

use serde_json::{json, Map, Value};

use crate::json_file::{read_object, write_object};
use crate::mcp;
use crate::{
    effective_reasoning_efforts, effort_matches, empty_info, ordered_models, trim_url,
    AgentContext, AgentError, AgentId, AgentInfo, AgentModel,
};

const PROVIDER_ID: &str = "agentx";
/// Pi's extended thinking levels, in Pi's own order.
const PI_THINKING_LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

fn settings_path(ctx: &AgentContext) -> PathBuf {
    ctx.pi_dir.join("settings.json")
}

fn models_path(ctx: &AgentContext) -> PathBuf {
    ctx.pi_dir.join("models.json")
}

pub(crate) fn config_files(ctx: &AgentContext) -> Vec<PathBuf> {
    vec![settings_path(ctx), models_path(ctx), mcp::pi_mcp_path(ctx)]
}

pub(crate) fn detected(ctx: &AgentContext) -> bool {
    ctx.pi_dir.exists() || settings_path(ctx).exists() || models_path(ctx).exists()
}

pub(crate) fn inspect(ctx: &AgentContext) -> Result<AgentInfo, AgentError> {
    let mut info = empty_info(ctx, AgentId::Pi, config_files(ctx));
    if !detected(ctx) {
        return Ok(info);
    }
    info.detected = true;

    let models = read_object(&models_path(ctx), "Pi models.json")?;
    let settings = read_object(&settings_path(ctx), "Pi settings.json")?;
    let Some(provider) = models
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get(PROVIDER_ID))
        .and_then(Value::as_object)
    else {
        return Ok(info);
    };

    let base_url = provider
        .get("baseUrl")
        .and_then(Value::as_str)
        .map(str::to_string);
    let api_key = provider.get("apiKey").and_then(Value::as_str);
    let default_provider = settings.get("defaultProvider").and_then(Value::as_str);
    let default_model = settings
        .get("defaultModel")
        .and_then(Value::as_str)
        .map(str::to_string);

    info.connected = default_provider == Some(PROVIDER_ID)
        && base_url
            .as_deref()
            .is_some_and(|url| trim_url(url) == format!("{}/v1", trim_url(&ctx.gateway_base_url)))
        && api_key.is_some_and(|value| ctx.owns_api_key(AgentId::Pi, value));
    info.base_url = base_url;
    info.model = default_model;
    Ok(info)
}

fn thinking_levels(efforts: &[String]) -> Option<Value> {
    if efforts.is_empty() {
        return None;
    }
    let mut levels = Map::new();
    for level in PI_THINKING_LEVELS {
        match efforts.iter().find(|effort| effort_matches(effort, level)) {
            Some(effort) => {
                // Pi maps its own level to the model's effort name; `off` is
                // sent as the vendor-neutral "none".
                let mapped = if level == "off" {
                    "none".to_string()
                } else {
                    effort.clone()
                };
                levels.insert(level.to_string(), Value::String(mapped));
            }
            None => {
                levels.insert(level.to_string(), Value::Null);
            }
        }
    }
    Some(Value::Object(levels))
}

fn model_entry(model: &AgentModel) -> Value {
    let efforts = effective_reasoning_efforts(model);
    let mut entry = json!({
        "id": model.id,
        "name": model.id,
        "reasoning": model.supports_reasoning(),
    });
    if let Some(levels) = thinking_levels(&efforts) {
        entry["thinkingLevelMap"] = levels;
    }
    if model.supports_image() {
        entry["input"] = json!(["text", "image"]);
    }
    if let Some(context) = model.context_window.filter(|value| *value > 0) {
        entry["contextWindow"] = json!(context);
    }
    if let Some(output) = model.max_output.filter(|value| *value > 0) {
        let bounded = match model.context_window.filter(|value| *value > 0) {
            Some(context) => output.min(context),
            None => output,
        };
        entry["maxTokens"] = json!(bounded);
    }
    entry
}

pub(crate) fn apply(
    ctx: &AgentContext,
    model: &str,
    models: &[AgentModel],
) -> Result<(), AgentError> {
    let model = model.trim();
    if model.is_empty() {
        return Err(AgentError::InvalidModel);
    }
    let ordered = ordered_models(models, model);

    let mut models_object = read_object(&models_path(ctx), "Pi models.json")?;
    let providers_value = models_object
        .entry("providers".to_string())
        .or_insert_with(|| Value::Object(Default::default()));
    let providers = providers_value
        .as_object_mut()
        .ok_or_else(|| AgentError::config("Pi models.json 的 providers 字段必须是对象"))?;
    let entries: Vec<Value> = ordered.iter().map(model_entry).collect();
    providers.insert(
        PROVIDER_ID.to_string(),
        json!({
            "name": "AgentX",
            "baseUrl": format!("{}/v1", ctx.gateway_base_url),
            "api": "openai-completions",
            "apiKey": ctx.api_key_for(AgentId::Pi),
            "compat": { "sendSessionAffinityHeaders": true },
            "models": entries,
        }),
    );

    let mut settings = read_object(&settings_path(ctx), "Pi settings.json")?;
    settings.insert(
        "defaultProvider".to_string(),
        Value::String(PROVIDER_ID.to_string()),
    );
    settings.insert("defaultModel".to_string(), Value::String(model.to_string()));
    ensure_enabled_model(&mut settings, model);

    write_object(&models_path(ctx), &models_object)?;
    write_object(&settings_path(ctx), &settings)?;
    Ok(())
}

fn ensure_enabled_model(settings: &mut serde_json::Map<String, Value>, model: &str) {
    let Some(Value::Array(list)) = settings.get_mut("enabledModels") else {
        return;
    };
    if list.is_empty() || !list.iter().all(Value::is_string) {
        return;
    }
    let reference = format!("{PROVIDER_ID}/{model}");
    let covered = list
        .iter()
        .filter_map(Value::as_str)
        .any(|pattern| pattern_covers(pattern, &reference));
    if !covered {
        list.push(Value::String(reference));
    }
}

fn pattern_covers(pattern: &str, reference: &str) -> bool {
    let pattern = pattern.trim().to_ascii_lowercase();
    let reference = reference.to_ascii_lowercase();
    let pattern = pattern
        .rsplit_once(':')
        .map(|(head, _)| head)
        .unwrap_or(pattern.as_str());
    if pattern.is_empty() {
        return false;
    }
    if !pattern.contains('*') {
        return pattern == reference;
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut rest = reference.as_str();
    if let Some(first) = parts.first() {
        if !rest.starts_with(first) {
            return false;
        }
        rest = &rest[first.len()..];
    }
    for (index, part) in parts.iter().enumerate().skip(1) {
        if index == parts.len() - 1 {
            return rest.ends_with(part);
        }
        let Some(position) = rest.find(part) else {
            return false;
        };
        rest = &rest[position + part.len()..];
    }
    true
}
