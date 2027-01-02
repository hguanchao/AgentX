use std::path::Path;

use serde_json::{Map, Value};

use crate::fsutil::{read_optional, write_atomic};
use crate::AgentError;

pub(crate) type JsonObject = Map<String, Value>;

pub(crate) fn read_object(path: &Path, label: &str) -> Result<JsonObject, AgentError> {
    let Some(content) = read_optional(path)? else {
        return Ok(JsonObject::new());
    };
    let value: Value = serde_json::from_str(&content)
        .map_err(|err| AgentError::config(format!("{label} 解析失败：{err}")))?;
    value
        .as_object()
        .cloned()
        .ok_or_else(|| AgentError::config(format!("{label} 的根节点必须是 JSON 对象")))
}

pub(crate) fn serialize_object(object: &JsonObject) -> Result<String, AgentError> {
    let mut output = serde_json::to_string_pretty(object)
        .map_err(|err| AgentError::config(format!("序列化 JSON 失败：{err}")))?;
    output.push('\n');
    Ok(output)
}

pub(crate) fn write_object(path: &Path, object: &JsonObject) -> Result<(), AgentError> {
    let content = serialize_object(object)?;
    write_atomic(path, &content)
}

pub(crate) fn get_str(object: &JsonObject, path: &[&str]) -> Option<String> {
    let (last, parents) = path.split_last()?;
    let mut current = object;
    for key in parents {
        current = current.get(*key)?.as_object()?;
    }
    current.get(*last)?.as_str().map(str::to_string)
}

pub(crate) fn set_str(
    object: &mut JsonObject,
    path: &[&str],
    value: String,
) -> Result<(), AgentError> {
    let (last, parents) = path
        .split_last()
        .ok_or_else(|| AgentError::config("JSON 字段路径不能为空"))?;
    if parents.is_empty() {
        object.insert((*last).to_string(), Value::String(value));
        return Ok(());
    }
    let mut current = object;
    for key in parents {
        let entry = current
            .entry((*key).to_string())
            .or_insert_with(|| Value::Object(JsonObject::new()));
        current = entry.as_object_mut().ok_or_else(|| {
            AgentError::config(format!(
                "配置字段 `{}` 不是对象，无法写入 {}",
                path.join("."),
                last
            ))
        })?;
    }
    current.insert((*last).to_string(), Value::String(value));
    Ok(())
}

pub(crate) fn remove_str(object: &mut JsonObject, path: &[&str]) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    if parents.is_empty() {
        object.remove(*last);
        return;
    }
    let mut current = object;
    for key in parents {
        let Some(next) = current.get_mut(*key).and_then(Value::as_object_mut) else {
            return;
        };
        current = next;
    }
    current.remove(*last);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_get_and_set_work() {
        let mut object = JsonObject::new();
        set_str(
            &mut object,
            &["security", "auth", "selectedType"],
            "gemini-api-key".into(),
        )
        .unwrap();
        assert_eq!(
            get_str(&object, &["security", "auth", "selectedType"]).as_deref(),
            Some("gemini-api-key")
        );
        set_str(&mut object, &["model"], "m".into()).unwrap();
        assert_eq!(get_str(&object, &["model"]).as_deref(), Some("m"));
        assert!(set_str(&mut object, &["model", "name"], "x".into()).is_err());

        remove_str(&mut object, &["security", "auth", "selectedType"]);
        assert_eq!(get_str(&object, &["security", "auth", "selectedType"]), None);
        remove_str(&mut object, &["model"]);
        assert_eq!(get_str(&object, &["model"]), None);
    }
}
