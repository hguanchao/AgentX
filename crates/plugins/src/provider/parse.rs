//! Parsing of the provider host JSON listing into [`super::views`] types.

use std::collections::HashMap;

use serde_json::Value;

use super::views::{
    model_protocol, ProviderAccountView, ProviderLoadError, ProviderMethodView, ProviderModelView,
    ProviderOptionView, ProviderView,
};

pub(super) fn parse_load_errors(init: &Value) -> Vec<ProviderLoadError> {
    let mut out = Vec::new();
    if let Some(list) = init.get("plugins").and_then(Value::as_array) {
        for item in list {
            let error = item
                .get("error")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string);
            if let Some(error) = error {
                out.push(ProviderLoadError {
                    spec: item
                        .get("spec")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    error,
                });
            }
        }
    }
    out
}

pub(super) fn localized_text(value: &Value, base_key: &str, lang_key: &str) -> String {
    if let Some(languages) = value.get(lang_key).and_then(Value::as_object) {
        for code in ["zh", "zh-CN", "zh-cn", "zh-Hans"] {
            if let Some(text) = languages.get(code).and_then(Value::as_str) {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
    }
    str_of(value, base_key)
}

pub(super) fn str_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

pub(super) fn bool_of(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// Whether an error text means the account's sign-in has expired. Mirrors
/// Magpie's own fallback plus the wording used by the CodeArts adapter.
pub(super) fn sign_in_expired_text(message: &str) -> bool {
    let text = message.trim().to_ascii_lowercase();
    if text.is_empty() {
        return false;
    }
    if text.contains("sign-in has expired")
        || text.contains("sign-in has lapsed")
        || text.contains("sign in again")
        || text.contains("security token has expired")
        || text.contains("token expired")
        || text.contains("token has expired")
        || text.contains("invalid_grant")
        || text.contains("登录已过期")
        || text.contains("登录过期")
        || text.contains("未登录")
        || text.contains("重新登录")
    {
        return true;
    }
    if let Some(index) = text.find("refresh token") {
        let tail = &text[index + "refresh token".len()..];
        let end = tail.find(['.', ';', '\n']).unwrap_or(tail.len());
        let segment = &tail[..end];
        if segment.contains("invalid") || segment.contains("revoked") || segment.contains("expired")
        {
            return true;
        }
    }
    false
}

pub(super) fn u64_of(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

pub(super) fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn parse_providers(value: &Value) -> Vec<ProviderView> {
    let list = value
        .as_array()
        .cloned()
        .or_else(|| value.get("providers").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    list.iter().map(parse_provider).collect()
}

pub(super) fn parse_provider(value: &Value) -> ProviderView {
    let id = str_of(value, "id");
    let default_npm = str_of(value, "npm");
    let methods = value
        .get("methods")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .enumerate()
                .map(|(index, item)| ProviderMethodView {
                    index,
                    kind: str_of(item, "type"),
                    label: str_of(item, "label"),
                    placeholder: str_of(item, "placeholder"),
                    keyless: bool_of(item, "keyless"),
                    key_asked: bool_of(item, "keyAsked"),
                })
                .collect()
        })
        .unwrap_or_default();
    let accounts: Vec<ProviderAccountView> = value
        .get("accounts")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    let key = str_of(item, "key");
                    let account_id = str_of(item, "accountId");
                    let plan = str_of(item, "plan");
                    let hint = str_of(item, "hint");
                    let label = [&hint, &account_id, &plan, &key]
                        .into_iter()
                        .find(|part| !part.trim().is_empty())
                        .cloned()
                        .unwrap_or_default();
                    ProviderAccountView {
                        key,
                        kind: str_of(item, "type"),
                        account_id,
                        plan,
                        hint,
                        label,
                        models: string_list(item.get("models")),
                        checkin_record: None,
                        lapsed: None,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let signed_in = bool_of(value, "signedIn") || !accounts.is_empty();
    // 未登录时宿主列出的 models 只是插件 config 里的内置默认清单，不是任何
    // 账号真实可用的模型；只有登录后才展示（以及进入路由）。
    let models = if signed_in {
        value
            .get("models")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .map(|item| {
                        let model_id = str_of(item, "id");
                        let api_id = {
                            let api = str_of(item, "apiId");
                            if api.trim().is_empty() {
                                model_id.clone()
                            } else {
                                api
                            }
                        };
                        let npm = {
                            let npm = str_of(item, "npm");
                            if npm.trim().is_empty() {
                                default_npm.clone()
                            } else {
                                npm
                            }
                        };
                        let name = {
                            let name = str_of(item, "name");
                            if name.trim().is_empty() {
                                model_id.clone()
                            } else {
                                name
                            }
                        };
                        let mut model = ProviderModelView {
                            id: model_id,
                            name,
                            npm,
                            url: str_of(item, "url"),
                            api_id,
                            context: u64_of(item, "context"),
                            output: u64_of(item, "output"),
                            reasoning: bool_of(item, "reasoning"),
                            image: bool_of(item, "image"),
                            inputs: string_list(item.get("inputs")),
                            variants: string_list(item.get("variants")),
                            selected: true,
                            free: bool_of(item, "free"),
                            rate: item.get("rate").and_then(Value::as_f64).unwrap_or(0.0),
                            rate_was: item.get("rateWas").and_then(Value::as_f64).unwrap_or(0.0),
                            tag: str_of(item, "tag"),
                            protocol: String::new(),
                        };
                        model.protocol = model_protocol(&model)
                            .map(|protocol| protocol.as_str().to_string())
                            .unwrap_or_default();
                        model
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let options = value
        .get("options")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let key = str_of(item, "key");
                    let label = localized_text(item, "label", "labels");
                    if key.is_empty() || label.is_empty() {
                        return None;
                    }
                    let default = bool_of(item, "default");
                    Some(ProviderOptionView {
                        key,
                        label,
                        description: localized_text(item, "description", "descriptions"),
                        default,
                        value: default,
                        confirm: localized_text(item, "confirm", "confirms"),
                        filters_models: bool_of(item, "filtersModels"),
                        placement: str_of(item, "placement"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let name = match id.as_str() {
        "codearts" => "华为云码".to_string(),
        "sensenova-token-plan" => "商汤日日新".to_string(),
        _ => str_of(value, "name"),
    };
    ProviderView {
        id,
        spec: str_of(value, "spec"),
        name,
        npm: default_npm,
        api: str_of(value, "api"),
        icon: str_of(value, "icon"),
        website: str_of(value, "website"),
        keys_url: str_of(value, "keysUrl"),
        signed_in,
        enabled: true,
        usage: bool_of(value, "usage"),
        checkin: bool_of(value, "checkin"),
        auto_checkin: false,
        options,
        methods,
        accounts,
        models,
        list_error: str_of(value, "listError"),
        model_settings: HashMap::new(),
        extra_models: Vec::new(),
        headers: HashMap::new(),
        extra_body: HashMap::new(),
        client_identity: agentx_core::ClientIdentity::Passthrough,
    }
}
