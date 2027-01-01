use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::backup;
use crate::fsutil::{read_optional, write_atomic};
use crate::mcp;
use crate::{
    effective_reasoning_efforts, effort_matches, empty_info, ordered_models, trim_url,
    AgentContext, AgentError, AgentId, AgentInfo, AgentModel,
};

const PROVIDER_VENDOR: &str = "agentx";
const DEFAULT_INPUT_TOKENS: u64 = 200_000;
const MAX_OUTPUT_TOKENS: u64 = 32_000;
/// WorkBuddy only shows a context-length picker when a model lists at least two sizes.
const SMALL_WINDOW: u64 = 200_000;
const WORKBUDDY_REASONING_LEVELS: [&str; 4] = ["low", "medium", "high", "max"];

fn models_path(ctx: &AgentContext) -> PathBuf {
    ctx.workbuddy_dir.join("models.json")
}

pub(crate) fn config_files(ctx: &AgentContext) -> Vec<PathBuf> {
    vec![models_path(ctx), mcp::workbuddy_mcp_path(ctx)]
}

pub(crate) fn detected(ctx: &AgentContext) -> bool {
    ctx.workbuddy_dir.exists() || models_path(ctx).is_file()
}

fn chat_url(ctx: &AgentContext) -> String {
    format!("{}/v1/chat/completions", trim_url(&ctx.gateway_base_url))
}

fn is_ours(entry: &Value, api_key: &str) -> bool {
    entry.as_object().is_some_and(|object| {
        object.get("vendor").and_then(Value::as_str) == Some(PROVIDER_VENDOR)
            || object.get("apiKey").and_then(Value::as_str) == Some(api_key)
    })
}

type WorkBuddyDoc = (Vec<Value>, Option<Map<String, Value>>);

/// Reads a WorkBuddy `models.json`, which is either a bare list or an object
/// whose `models` property is the list. Other object properties are preserved.
fn read_doc(path: &Path) -> Result<WorkBuddyDoc, AgentError> {
    let Some(content) = read_optional(path)? else {
        return Ok((Vec::new(), None));
    };
    let value: Value = serde_json::from_str(&content)
        .map_err(|err| AgentError::config(format!("WorkBuddy models.json 解析失败：{err}")))?;
    match value {
        Value::Array(entries) => Ok((entries, None)),
        Value::Object(mut object) => {
            let entries = match object.remove("models") {
                Some(Value::Array(entries)) => entries,
                Some(_) => {
                    return Err(AgentError::config(
                        "WorkBuddy models.json 的 models 字段必须是数组",
                    ))
                }
                None => Vec::new(),
            };
            Ok((entries, Some(object)))
        }
        _ => Err(AgentError::config(
            "WorkBuddy models.json 的根节点必须是数组或对象",
        )),
    }
}

pub(crate) fn inspect(ctx: &AgentContext) -> Result<AgentInfo, AgentError> {
    let mut info = empty_info(ctx, AgentId::WorkBuddy, config_files(ctx));
    if !detected(ctx) {
        return Ok(info);
    }
    info.detected = true;

    let (entries, _) = read_doc(&models_path(ctx))?;
    let derived_key = ctx.api_key_for(AgentId::WorkBuddy);
    let ours: Vec<&Value> = entries
        .iter()
        .filter(|entry| is_ours(entry, &derived_key) || is_ours(entry, &ctx.api_key))
        .collect();
    let Some(first) = ours.first() else {
        return Ok(info);
    };
    let Some(object) = first.as_object() else {
        return Ok(info);
    };
    let url = object
        .get("url")
        .and_then(Value::as_str)
        .map(str::to_string);
    let api_key = object.get("apiKey").and_then(Value::as_str);
    let ids: Vec<String> = ours
        .iter()
        .filter_map(|entry| {
            entry
                .as_object()
                .and_then(|object| object.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect();
    // WorkBuddy 的当前模型不在配置文件里，使用 AgentX 记录的选择，旧配置回退到首个条目
    info.model = backup::selected_model(ctx, AgentId::WorkBuddy)
        .filter(|selected| ids.iter().any(|id| id == selected))
        .or_else(|| ids.first().cloned());
    info.connected = url
        .as_deref()
        .is_some_and(|value| trim_url(value) == chat_url(ctx))
        && api_key.is_some_and(|value| ctx.owns_api_key(AgentId::WorkBuddy, value));
    info.base_url = url;
    Ok(info)
}

fn reasoning_config(model: &AgentModel) -> (Vec<&'static str>, bool) {
    let efforts = effective_reasoning_efforts(model);
    let can_disable = efforts.iter().any(|effort| effort_matches(effort, "off"));
    let mut levels = Vec::new();
    for level in WORKBUDDY_REASONING_LEVELS {
        if efforts.iter().any(|effort| effort_matches(effort, level)) {
            levels.push(level);
        }
    }
    (levels, can_disable)
}

fn default_effort(levels: &[&'static str]) -> &'static str {
    if levels.contains(&"medium") {
        "medium"
    } else {
        levels[levels.len() / 2]
    }
}

fn model_entry(model: &AgentModel, ctx: &AgentContext, url: &str) -> Value {
    let context = model.context_window.unwrap_or(DEFAULT_INPUT_TOKENS).max(1);
    let output = model
        .max_output
        .unwrap_or(MAX_OUTPUT_TOKENS)
        .min(context)
        .max(1);
    let (levels, can_disable) = reasoning_config(model);
    let reasoning = !levels.is_empty();
    let mut entry = json!({
        "id": model.id,
        "name": model.id,
        "vendor": PROVIDER_VENDOR,
        "apiKey": ctx.api_key_for(AgentId::WorkBuddy),
        "url": url,
        "maxInputTokens": context,
        "maxOutputTokens": output,
        "supportsToolCall": model.supports_tools(),
        "supportsImages": model.supports_image(),
        "supportsReasoning": reasoning,
    });
    // 列出两个上下文规格后 WorkBuddy 才会在模型菜单里提供上下文大小选择
    if context > SMALL_WINDOW {
        entry["contextWindow"] = json!({
            "supportedLengths": [SMALL_WINDOW, context],
            "defaultLength": context,
        });
    }
    if reasoning {
        entry["reasoning"] = json!({
            "supportedEfforts": levels,
            "canDisableThinking": can_disable,
            "defaultEffort": default_effort(&levels),
        });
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
    let ids: Vec<String> = ordered.iter().map(|item| item.id.clone()).collect();
    let path = models_path(ctx);
    let (entries, rest) = read_doc(&path)?;

    let mut kept = Vec::new();
    let mut insert_at = None;
    let mut old_ids = Vec::new();
    let derived_key = ctx.api_key_for(AgentId::WorkBuddy);
    for entry in entries {
        if is_ours(&entry, &derived_key) || is_ours(&entry, &ctx.api_key) {
            if insert_at.is_none() {
                insert_at = Some(kept.len());
            }
            if let Some(id) = entry
                .as_object()
                .and_then(|object| object.get("id"))
                .and_then(Value::as_str)
            {
                old_ids.push(id.to_string());
            }
        } else {
            kept.push(entry);
        }
    }

    let url = chat_url(ctx);
    let ours: Vec<Value> = ordered
        .iter()
        .map(|item| model_entry(item, ctx, &url))
        .collect();
    let at = insert_at.unwrap_or(kept.len());
    let mut combined: Vec<Value> = Vec::with_capacity(kept.len() + ours.len());
    combined.extend(kept.drain(..at));
    combined.extend(ours);
    combined.extend(kept);

    let output = match rest {
        Some(mut object) => {
            if let Some(Value::Array(available)) = object.get_mut("availableModels") {
                if !available.is_empty() && available.iter().all(Value::is_string) {
                    available.retain(|value| {
                        value
                            .as_str()
                            .is_none_or(|id| !old_ids.iter().any(|old| old == id))
                    });
                    available.extend(ids.iter().cloned().map(Value::String));
                }
            }
            object.insert("models".to_string(), Value::Array(combined));
            Value::Object(object)
        }
        None => Value::Array(combined),
    };
    let mut content = serde_json::to_string_pretty(&output)
        .map_err(|err| AgentError::config(format!("序列化 WorkBuddy models.json 失败：{err}")))?;
    content.push('\n');
    write_atomic(&path, &content)
}
