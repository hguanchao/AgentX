use std::path::PathBuf;

use serde_json::{json, Map, Value};

use crate::backup;
use crate::json_file::{read_object, write_object};
use crate::mcp;
use crate::{
    effective_reasoning_efforts, effort_matches, empty_info, ordered_models, trim_url,
    AgentContext, AgentError, AgentId, AgentInfo, AgentModel,
};

const PROVIDER_ID: &str = "agentx";
const OUTPUT_LIMIT: u64 = 32_000;
const ZCODE_REASONING_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

fn v2_dir(ctx: &AgentContext) -> PathBuf {
    ctx.zcode_dir.join("v2")
}

fn config_path(ctx: &AgentContext) -> PathBuf {
    v2_dir(ctx).join("config.json")
}

fn provider_config_path(ctx: &AgentContext) -> PathBuf {
    v2_dir(ctx).join("provider_config.json")
}

pub(crate) fn config_files(ctx: &AgentContext) -> Vec<PathBuf> {
    vec![
        config_path(ctx),
        provider_config_path(ctx),
        mcp::zcode_mcp_path(ctx),
    ]
}

pub(crate) fn detected(ctx: &AgentContext) -> bool {
    ctx.zcode_dir.exists() || config_path(ctx).is_file() || provider_config_path(ctx).is_file()
}

fn provider_rules(rules: &Map<String, Value>) -> Option<&Vec<Value>> {
    rules
        .get("config")?
        .as_object()?
        .get("providerConfigRules")?
        .as_object()?
        .get("providerRules")?
        .as_array()
}

fn model_ids(object: &Map<String, Value>) -> Vec<String> {
    for key in ["modelOrder", "personalModelIds"] {
        if let Some(ids) = object.get(key).and_then(Value::as_array) {
            let list: Vec<String> = ids
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            if !list.is_empty() {
                return list;
            }
        }
    }
    Vec::new()
}

/// ZCode keeps the active model in its window rather than in a file, so AgentX
/// remembers the last selected model in a sidecar and falls back to the first
/// catalog entry for configs written before the sidecar existed.
fn selected_model(ctx: &AgentContext, ids: &[String]) -> Option<String> {
    backup::selected_model(ctx, AgentId::ZCode)
        .filter(|selected| ids.iter().any(|id| id == selected))
        .or_else(|| ids.first().cloned())
}

pub(crate) fn inspect(ctx: &AgentContext) -> Result<AgentInfo, AgentError> {
    let mut info = empty_info(ctx, AgentId::ZCode, config_files(ctx));
    if !detected(ctx) {
        return Ok(info);
    }
    info.detected = true;

    let rules = read_object(&provider_config_path(ctx), "ZCode provider_config.json")?;
    let config = read_object(&config_path(ctx), "ZCode config.json")?;
    let expected_base = trim_url(&ctx.gateway_base_url);

    if let Some(rule) = provider_rules(&rules).and_then(|items| {
        items
            .iter()
            .find(|rule| rule.get("providerId").and_then(Value::as_str) == Some(PROVIDER_ID))
    }) {
        let enabled = rule.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let Some(rule_config) = rule.get("config").and_then(Value::as_object) else {
            return Ok(info);
        };
        let access = rule_config.get("access").and_then(Value::as_object);
        let api = rule_config.get("api").and_then(Value::as_object);
        let base_url = api
            .and_then(|value| value.get("baseUrl"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let api_type = api
            .and_then(|value| value.get("type"))
            .and_then(Value::as_str);
        let api_key = access
            .and_then(|value| value.get("apiKey"))
            .and_then(Value::as_str);
        info.connected = enabled
            && api_type == Some("anthropic-messages")
            && base_url
                .as_deref()
                .is_some_and(|url| trim_url(url) == expected_base)
            && api_key.is_some_and(|value| ctx.owns_api_key(AgentId::ZCode, value));
        info.base_url = base_url;
        let ids = model_ids(rule_config);
        info.model = selected_model(ctx, &ids);
    } else if let Some(provider) = config
        .get("provider")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get(PROVIDER_ID))
        .and_then(Value::as_object)
    {
        let kind = provider.get("kind").and_then(Value::as_str);
        let options = provider.get("options").and_then(Value::as_object);
        let base_url = options
            .and_then(|value| value.get("baseURL"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let api_key = options
            .and_then(|value| value.get("apiKey"))
            .and_then(Value::as_str);
        info.connected = kind == Some("anthropic")
            && base_url
                .as_deref()
                .is_some_and(|url| trim_url(url) == expected_base)
            && api_key.is_some_and(|value| ctx.owns_api_key(AgentId::ZCode, value));
        info.base_url = base_url;
        let ids: Vec<String> = provider
            .get("models")
            .and_then(Value::as_object)
            .map(|models| models.keys().cloned().collect())
            .unwrap_or_default();
        info.model = selected_model(ctx, &ids);
    }
    Ok(info)
}

fn provider_config_rule(ctx: &AgentContext, models: &[AgentModel]) -> Value {
    let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
    json!({
        "providerId": PROVIDER_ID,
        "providerName": "AgentX",
        "enabled": true,
        "config": {
            "group": "standard-personal",
            "access": { "type": "api-key", "apiKey": ctx.api_key_for(AgentId::ZCode) },
            "api": {
                "type": "anthropic-messages",
                "baseUrl": trim_url(&ctx.gateway_base_url),
            },
            "personalModelIds": ids,
            "modelOrder": ids,
        },
    })
}

fn reasoning_levels(model: &AgentModel) -> Vec<&'static str> {
    let efforts = effective_reasoning_efforts(model);
    if efforts.is_empty() {
        return Vec::new();
    }
    let mut levels: Vec<&'static str> = Vec::new();
    if efforts.iter().any(|effort| effort_matches(effort, "off")) {
        levels.push("disabled");
    }
    for level in ZCODE_REASONING_LEVELS {
        if efforts.iter().any(|effort| effort_matches(effort, level)) {
            levels.push(level);
        }
    }
    levels
}

fn default_level<'a>(levels: &'a [&'a str]) -> Option<&'a str> {
    if levels.is_empty() {
        return None;
    }
    if levels.contains(&"medium") {
        return Some("medium");
    }
    let enabled: Vec<&str> = levels
        .iter()
        .copied()
        .filter(|level| *level != "disabled")
        .collect();
    if enabled.is_empty() {
        Some(levels[0])
    } else {
        Some(enabled[enabled.len() / 2])
    }
}

fn thinking_budget(level: &str) -> u64 {
    match level {
        "low" => 4_096,
        "medium" => 10_000,
        "high" => 24_000,
        "xhigh" | "max" => 32_000,
        _ => 10_000,
    }
}

fn provider_options(levels: &[&str]) -> Map<String, Value> {
    let mut out = Map::new();
    for level in levels {
        let thinking = if *level == "disabled" {
            json!({ "type": "disabled" })
        } else {
            json!({ "type": "enabled", "budget_tokens": thinking_budget(level) })
        };
        out.insert((*level).to_string(), json!({ "thinking": thinking }));
    }
    out
}

fn bounded_output(model: &AgentModel) -> Option<u64> {
    let output = model.max_output.filter(|value| *value > 0)?;
    Some(match model.context_window.filter(|value| *value > 0) {
        Some(context) => output.min(context),
        None => output,
    })
}

fn model_rule(model: &AgentModel) -> Value {
    let mut properties = Map::new();
    properties.insert(
        "inputFormat".to_string(),
        json!({ "supportsImage": model.supports_image() }),
    );
    if let Some(context) = model.context_window.filter(|value| *value > 0) {
        properties.insert("contextWindow".to_string(), json!(context));
    }
    let mut option_specs = Map::new();
    option_specs.insert(
        "maxOutputTokens".to_string(),
        json!({ "max": bounded_output(model).unwrap_or(OUTPUT_LIMIT) }),
    );
    let levels = reasoning_levels(model);
    if !levels.is_empty() {
        option_specs.insert("reasoningLevel".to_string(), json!({ "values": levels }));
    }
    json!({
        "providerId": PROVIDER_ID,
        "modelId": model.id,
        "config": {
            "properties": Value::Object(properties),
            "optionSpecs": Value::Object(option_specs),
        },
    })
}

fn config_models(models: &[AgentModel]) -> Map<String, Value> {
    let mut out = Map::new();
    for model in models {
        let context = model
            .context_window
            .filter(|value| *value > 0)
            .unwrap_or(128_000);
        let output = bounded_output(model).unwrap_or(OUTPUT_LIMIT).min(context);
        let mut input = vec!["text"];
        if model.supports_image() {
            input.push("image");
        }
        if model.input_types.iter().any(|kind| kind == "video") {
            input.push("video");
        }
        let mut entry = json!({
            "name": model.id,
            "limit": { "context": context, "output": output },
            "modalities": { "input": input, "output": ["text"] },
        });
        let levels = reasoning_levels(model);
        if !levels.is_empty() {
            let default_level = default_level(&levels).unwrap_or(levels[0]);
            entry["reasoning"] = json!({
                "enabled": true,
                "levels": levels,
                "defaultLevel": default_level,
                "providerOptionsByLevel": provider_options(&levels),
            });
        }
        out.insert(model.id.clone(), entry);
    }
    out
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

    let mut config = read_object(&config_path(ctx), "ZCode config.json")?;
    {
        let providers_value = config
            .entry("provider".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        let providers = providers_value
            .as_object_mut()
            .ok_or_else(|| AgentError::config("ZCode config.json 的 provider 字段必须是对象"))?;
        providers.insert(
            PROVIDER_ID.to_string(),
            json!({
                "name": "AgentX",
                "kind": "anthropic",
                "enabled": true,
                "source": "custom",
                "options": {
                    "apiKey": ctx.api_key_for(AgentId::ZCode),
                    "baseURL": trim_url(&ctx.gateway_base_url),
                },
                "models": Value::Object(config_models(&ordered)),
            }),
        );
    }
    write_object(&config_path(ctx), &config)?;

    let mut rules = read_object(&provider_config_path(ctx), "ZCode provider_config.json")?;
    rules
        .entry("schemaVersion".to_string())
        .or_insert_with(|| json!(1));
    {
        let config_value = rules
            .entry("config".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        let rule_config = config_value.as_object_mut().ok_or_else(|| {
            AgentError::config("ZCode provider_config.json 的 config 字段必须是对象")
        })?;

        {
            let provider_config_rules = rule_config
                .entry("providerConfigRules".to_string())
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
                .ok_or_else(|| {
                    AgentError::config(
                        "ZCode provider_config.json 的 providerConfigRules 字段必须是对象",
                    )
                })?;
            let provider_rules = provider_config_rules
                .entry("providerRules".to_string())
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
                .ok_or_else(|| {
                    AgentError::config("ZCode provider_config.json 的 providerRules 字段必须是数组")
                })?;
            let replacement = provider_config_rule(ctx, &ordered);
            replace_provider_rule(provider_rules, replacement);
        }

        {
            let model_config_rules = rule_config
                .entry("modelConfigRules".to_string())
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
                .ok_or_else(|| {
                    AgentError::config(
                        "ZCode provider_config.json 的 modelConfigRules 字段必须是对象",
                    )
                })?;
            let model_rules = model_config_rules
                .entry("providerModelRules".to_string())
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
                .ok_or_else(|| {
                    AgentError::config(
                        "ZCode provider_config.json 的 providerModelRules 字段必须是数组",
                    )
                })?;
            model_rules
                .retain(|rule| rule.get("providerId").and_then(Value::as_str) != Some(PROVIDER_ID));
            model_rules.extend(ordered.iter().map(model_rule));
            model_config_rules
                .entry("manualProviderModelRules".to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
        }
    }
    write_object(&provider_config_path(ctx), &rules)?;
    Ok(())
}

fn replace_provider_rule(rules: &mut Vec<Value>, replacement: Value) {
    if let Some(existing) = rules
        .iter_mut()
        .find(|rule| rule.get("providerId").and_then(Value::as_str) == Some(PROVIDER_ID))
    {
        *existing = replacement;
    } else {
        rules.push(replacement);
    }
}
