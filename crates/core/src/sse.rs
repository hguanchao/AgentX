use serde_json::Value;

/// Rewrites `model` inside an SSE `data:` line while leaving comments, event
/// headers, blank separators and `[DONE]` untouched.
///
/// Input lines are expected without trailing newline characters; the returned
/// string is also newline-free.
pub fn rewrite_sse_line(line: &str, requested_model: &str) -> String {
    let Some(data) = strip_data_prefix(line) else {
        return line.to_string();
    };

    let trimmed = data.trim();
    if trimmed.is_empty() || trimmed == "[DONE]" {
        return line.to_string();
    }

    let Ok(mut value) = serde_json::from_str::<Value>(trimmed) else {
        return line.to_string();
    };

    let mut changed = false;
    if let Some(obj) = value.as_object_mut() {
        if obj.get("model").and_then(Value::as_str).is_some() {
            obj.insert(
                "model".to_string(),
                Value::String(requested_model.to_string()),
            );
            changed = true;
        }
    }

    if !changed {
        return line.to_string();
    }

    match serde_json::to_string(&value) {
        Ok(json) => format!("data: {json}"),
        Err(_) => line.to_string(),
    }
}

/// Extracts token usage from a `data:` line if the chunk carries it.
pub fn usage_from_line(line: &str) -> Option<crate::ir::Usage> {
    let data = strip_data_prefix(line)?.trim();
    if data.is_empty() || data == "[DONE]" {
        return None;
    }
    let value: Value = serde_json::from_str(data).ok()?;
    crate::ir::Usage::from_value(&value)
}

fn strip_data_prefix(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("data:")?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_only_data_lines_with_model() {
        assert_eq!(rewrite_sse_line(": keepalive", "gpt-x"), ": keepalive");
        assert_eq!(rewrite_sse_line("", "gpt-x"), "");
        assert_eq!(
            rewrite_sse_line("event: message", "gpt-x"),
            "event: message"
        );
        assert_eq!(rewrite_sse_line("data: [DONE]", "gpt-x"), "data: [DONE]");

        let out = rewrite_sse_line(
            r#"data: {"id":"1","model":"deepseek-chat","choices":[]}"#,
            "client-model",
        );
        let v: Value = serde_json::from_str(out.strip_prefix("data: ").unwrap()).unwrap();
        assert_eq!(v["model"], "client-model");
    }

    #[test]
    fn keeps_unparseable_payload_verbatim() {
        let raw = "data: {not json";
        assert_eq!(rewrite_sse_line(raw, "m"), raw);
    }

    #[test]
    fn extracts_usage_from_usage_chunk() {
        let u = usage_from_line(
            r#"data: {"model":"m","choices":[],"usage":{"prompt_tokens":10,"completion_tokens":4,"total_tokens":14}}"#,
        )
        .unwrap();
        assert_eq!(u.prompt_tokens, 10);
        assert_eq!(u.total_tokens, 14);
        assert!(usage_from_line("data: [DONE]").is_none());
    }
}
