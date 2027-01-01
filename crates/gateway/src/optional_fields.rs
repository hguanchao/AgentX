//! Automatic fallback for optional request fields an upstream explicitly
//! refuses by name. Only root-level optional fields are dropped; the refusal
//! is remembered per provider + protocol for later requests.

use std::collections::HashSet;
use std::sync::OnceLock;

use agentx_core::Protocol;
use regex::Regex;
use serde_json::Value;

use crate::upstream::UpstreamFailure;
use crate::AppState;

/// Request options an upstream may legitimately not support. Required fields
/// (`model`, `messages`, `input`, `stream`, `tools`, ...) are deliberately
/// excluded so a refusal never silently strips core request semantics.
const OPTIONAL_FIELDS: &[&str] = &[
    "store",
    "metadata",
    "service_tier",
    "prompt_cache_key",
    "prompt_cache_retention",
    "prompt_cache_options",
    "safety_identifier",
    "stream_options",
    "parallel_tool_calls",
    "verbosity",
    "thinking",
    "enable_thinking",
    "reasoning",
    "reasoning_effort",
    "temperature",
    "top_p",
    "top_k",
    "presence_penalty",
    "frequency_penalty",
];

pub(crate) fn drop_cached_unsupported_fields(
    state: &AppState,
    provider_id: &str,
    protocol: Protocol,
    body: &mut Value,
) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    for field in OPTIONAL_FIELDS {
        if state.is_field_unsupported(provider_id, protocol.as_str(), field) {
            obj.remove(*field);
        }
    }
}

/// Parses an upstream 400/422 error and, when it explicitly names unsupported
/// optional root fields present in `body`, removes them and caches that
/// refusal. Returns whether the request should be sent again.
pub(crate) fn drop_refused_optional_fields(
    state: &AppState,
    provider_id: &str,
    protocol: Protocol,
    body: &mut Value,
    failure: &UpstreamFailure,
) -> bool {
    let UpstreamFailure::Http {
        status,
        body: error_body,
        ..
    } = failure
    else {
        return false;
    };
    if !matches!(status.as_u16(), 400 | 422) {
        return false;
    }
    if body.as_object().is_none() {
        return false;
    }

    let mut texts: Vec<String> = Vec::new();
    let mut structured: HashSet<String> = HashSet::new();
    match serde_json::from_slice::<Value>(error_body) {
        Ok(value) => collect_faults(&value, &mut texts, &mut structured),
        Err(_) => texts.push(String::from_utf8_lossy(error_body).into_owned()),
    }
    if texts.is_empty() && structured.is_empty() {
        return false;
    }

    let mut dropped = false;
    let Some(obj) = body.as_object_mut() else {
        return false;
    };
    for field in OPTIONAL_FIELDS {
        if !obj.contains_key(*field) {
            continue;
        }
        let refused =
            structured.contains(*field) || texts.iter().any(|text| text_refuses_field(text, field));
        if refused {
            obj.remove(*field);
            state.mark_field_unsupported(provider_id, protocol.as_str(), field);
            dropped = true;
        }
    }
    dropped
}

fn collect_faults(value: &Value, texts: &mut Vec<String>, structured: &mut HashSet<String>) {
    match value {
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                if let Ok(inner) = serde_json::from_str::<Value>(trimmed) {
                    collect_faults(&inner, texts, structured);
                }
            }
            texts.push(text.clone());
        }
        Value::Array(items) => {
            for item in items {
                collect_faults(item, texts, structured);
            }
        }
        Value::Object(map) => {
            if map.get("type").and_then(Value::as_str) == Some("extra_forbidden")
                || map.get("code").and_then(Value::as_str) == Some("extra_forbidden")
            {
                if let Some(loc) = map.get("loc").and_then(Value::as_array) {
                    let name = match loc.as_slice() {
                        [name] => name.as_str(),
                        [root, name]
                            if root
                                .as_str()
                                .is_some_and(|root| root.eq_ignore_ascii_case("body")) =>
                        {
                            name.as_str()
                        }
                        _ => None,
                    };
                    if let Some(name) = name {
                        structured.insert(name.to_string());
                    }
                }
            }
            if matches!(
                map.get("code").and_then(Value::as_str),
                Some("unsupported_parameter")
            ) {
                if let Some(param) = map.get("param").and_then(Value::as_str) {
                    let param = param.strip_prefix("body.").unwrap_or(param);
                    structured.insert(param.to_string());
                }
            }
            for (key, child) in map {
                // Never inspect request input echoes for field names.
                if matches!(
                    key.as_str(),
                    "input" | "messages" | "prompt" | "choices" | "content"
                ) {
                    continue;
                }
                collect_faults(child, texts, structured);
            }
        }
        _ => {}
    }
}

fn text_refuses_field(text: &str, field: &str) -> bool {
    let unknown = unknown_field_regex();
    for caps in unknown.captures_iter(text) {
        if caps.get(1).map(|m| m.as_str()) != Some(field) {
            continue;
        }
        if let Some(m) = caps.get(0) {
            let tail = text[m.end()..].trim_start().to_ascii_lowercase();
            if tail.starts_with("at ")
                && !tail.starts_with("at '':")
                && !tail.starts_with("at \"\":")
            {
                continue;
            }
        }
        return true;
    }
    let unquoted = unquoted_unsupported_regex();
    for caps in unquoted.captures_iter(text) {
        if caps.get(1).map(|m| m.as_str()) == Some(field) {
            return true;
        }
    }
    let chinese = chinese_refused_regex();
    for caps in chinese.captures_iter(text) {
        if caps.get(1).map(|m| m.as_str()) == Some(field) {
            return true;
        }
    }
    let rejected = rejected_field_regex();
    for caps in rejected.captures_iter(text) {
        if caps.get(1).map(|m| m.as_str()) == Some(field) {
            return true;
        }
    }
    if let Some(caps) = leading_rejected_regex().captures(text) {
        if caps.get(1).map(|m| m.as_str()) == Some(field) {
            return true;
        }
    }
    let extra = extra_inputs_regex();
    for caps in extra.captures_iter(text) {
        if caps.get(1).map(|m| m.as_str()) == Some(field) {
            return true;
        }
    }
    let list = unsupported_list_regex();
    for caps in list.captures_iter(text) {
        // A named location concerns a nested field, not the root field.
        if let Some(m) = caps.get(0) {
            let tail = text[m.end()..].trim_start().to_ascii_lowercase();
            if tail.starts_with("at ") {
                continue;
            }
        }
        if let Some(fields) = caps.get(1) {
            if fields
                .as_str()
                .split(',')
                .any(|item| item.trim().trim_matches(|c| matches!(c, '\'' | '"' | '`')) == field)
            {
                return true;
            }
        }
    }
    if field == "service_tier" {
        let tier = tier_value_rejected_regex();
        for caps in tier.captures_iter(text) {
            if caps.get(1).map(|m| m.as_str()) == Some(field) {
                return true;
            }
        }
    }
    false
}

fn unknown_field_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)\b(?:unknown (?:name|field|parameter)|unsupported (?:parameter|field|property|argument)|unrecognized (?:request )?(?:argument|parameter)(?: supplied)?):?\s*['"`]([a-z_]+)['"`]"#)
            .expect("valid optional-field regex")
    })
}

fn unquoted_unsupported_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)\bunsupported (?:parameter|field|property|argument):\s*([a-z_]+)\b"#)
            .expect("valid optional-field regex")
    })
}

fn chinese_refused_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?:未知|未识别|不支持|不允许|无效)(?:的)?(?:请求)?(?:字段|参数|属性)\s*[:：]?\s*['"`「“]?([a-z_]+)"#)
            .expect("valid optional-field regex")
    })
}

fn rejected_field_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)(?:^|\b(?:parameter|field|property|argument)\s+)['"`]([a-z_]+)['"`]\s+(?:is\s+)?(?:unsupported|not supported)\b"#)
            .expect("valid optional-field regex")
    })
}

fn leading_rejected_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)^\s*([a-z_]+)\s+is\s+(?:unsupported|not supported)\b"#)
            .expect("valid optional-field regex")
    })
}

fn extra_inputs_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?im)(?:^|;)\s*(?:body\.)?([a-z_]+)(?:[ \t]*:[ \t]*|[ \t]*\r?\n[ \t]*)extra inputs are not permitted\b"#)
            .expect("valid optional-field regex")
    })
}

fn unsupported_list_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)\b(?:does not support (?:this|these) (?:request )?(?:field|fields|parameter|parameters|property|properties|argument|arguments)|unsupported parameter(?:s|\(s\)))\s*:\s*((?:['"`][a-z_]+['"`]|[a-z_]+)(?:\s*,\s*(?:['"`][a-z_]+['"`]|[a-z_]+))*)(?:\s|$|[.;](?:\s|$))"#)
            .expect("valid optional-field regex")
    })
}

fn tier_value_rejected_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)['"`][^'"`]{0,64}['"`]\s+is\s+(?:unsupported|not supported)\s+for\s+['"`]([a-z_]+)['"`]"#)
            .expect("valid optional-field regex")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_explicit_unsupported_optional_fields() {
        assert!(text_refuses_field(
            "Unsupported parameter: 'stream_options' is not supported with this model.",
            "stream_options"
        ));
        assert!(text_refuses_field(
            "未知请求字段：prompt_cache_retention",
            "prompt_cache_retention"
        ));
        assert!(text_refuses_field(
            "Unsupported parameter(s): `store`, `metadata`",
            "metadata"
        ));
        assert!(text_refuses_field(
            "body.service_tier: Extra inputs are not permitted",
            "service_tier"
        ));
    }

    #[test]
    fn ignores_value_refusals_and_nested_locations() {
        assert!(!text_refuses_field(
            "'1.5' is not supported for 'temperature'",
            "temperature"
        ));
        assert!(!text_refuses_field(
            "temperature must be between 0 and 2",
            "temperature"
        ));
        assert!(!text_refuses_field(
            "Unknown name 'reasoning' at 'generationConfig.thinkingConfig'",
            "reasoning"
        ));
    }
}
