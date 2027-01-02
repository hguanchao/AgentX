//! Web search adapters (Tavily / Brave / Exa / SearXNG), provider-native
//! search fallback, and safe public web fetching.

use std::net::IpAddr;
use std::time::Duration;

use agentx_config::{
    AppConfig, CapabilityTarget, NativeSearchMode, ProviderConfig, SearchApiConfig, SearchApiKind,
    SearchPreference, SearchProviderChoice,
};
use agentx_core::Protocol;
use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use super::{
    all_providers, capability_candidates, provider_auth_headers, provider_media_base,
    resolve_model, CapError,
};
use crate::AppState;

const MAX_FETCH_BYTES: usize = 5 * 1024 * 1024;

fn trim_base(base: &str) -> String {
    base.trim().trim_end_matches('/').to_string()
}

fn endpoint(base: &str, path: &str) -> String {
    let base = trim_base(base);
    if base.ends_with(path) {
        base
    } else {
        format!("{base}{path}")
    }
}

fn search_http_error(status: reqwest::StatusCode, body: &[u8]) -> String {
    let message = agentx_core::codec::extract_upstream_error_message(body);
    format!("HTTP {status} {message}")
}

fn normalize_result(title: Value, url: Value, snippet: Value, content: Value) -> Value {
    json!({
        "title": title.as_str().unwrap_or_default().trim(),
        "url": url.as_str().unwrap_or_default().trim(),
        "snippet": snippet.as_str().unwrap_or_default().trim(),
        "content": content.as_str().unwrap_or_default().trim(),
    })
}

async fn search_tavily(
    state: &AppState,
    api: &SearchApiConfig,
    key: &str,
    query: &str,
    count: u8,
    limit: u32,
) -> Result<Vec<Value>, String> {
    let base = if api.base_url.trim().is_empty() {
        "https://api.tavily.com"
    } else {
        api.base_url.trim()
    };
    let url = endpoint(base, "/search");
    let body = json!({
        "api_key": key,
        "query": query,
        "max_results": count,
        "include_answer": false,
        "include_raw_content": false,
    });
    let response = state
        .inner
        .http
        .post(&url)
        .header("Authorization", format!("Bearer {key}"))
        .timeout(Duration::from_secs(45))
        .json(&body)
        .send()
        .await
        .map_err(|err| err.to_string())?;
    let status = response.status();
    let bytes = response.bytes().await.unwrap_or_default();
    if !status.is_success() {
        return Err(search_http_error(status, &bytes));
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    let mut out = Vec::new();
    if let Some(items) = value.get("results").and_then(Value::as_array) {
        for item in items.iter().take(count as usize) {
            let content = item
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let content: String = content.chars().take(limit as usize).collect();
            out.push(normalize_result(
                item.get("title").cloned().unwrap_or(Value::Null),
                item.get("url").cloned().unwrap_or(Value::Null),
                item.get("content").cloned().unwrap_or(Value::Null),
                Value::String(content),
            ));
        }
    }
    Ok(out)
}

async fn search_brave(
    state: &AppState,
    api: &SearchApiConfig,
    key: &str,
    query: &str,
    count: u8,
) -> Result<Vec<Value>, String> {
    let base = if api.base_url.trim().is_empty() {
        "https://api.search.brave.com/res/v1"
    } else {
        api.base_url.trim()
    };
    let base = endpoint(base, "/web/search");
    let response = state
        .inner
        .http
        .get(&base)
        .query(&[("q", query), ("count", &count.to_string())])
        .header("X-Subscription-Token", key)
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(45))
        .send()
        .await
        .map_err(|err| err.to_string())?;
    let status = response.status();
    let bytes = response.bytes().await.unwrap_or_default();
    if !status.is_success() {
        return Err(search_http_error(status, &bytes));
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    let mut out = Vec::new();
    if let Some(items) = value.pointer("/web/results").and_then(Value::as_array) {
        for item in items.iter().take(count as usize) {
            let description = item
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default();
            out.push(normalize_result(
                item.get("title").cloned().unwrap_or(Value::Null),
                item.get("url").cloned().unwrap_or(Value::Null),
                Value::String(description.to_string()),
                Value::String(description.to_string()),
            ));
        }
    }
    Ok(out)
}

async fn search_exa(
    state: &AppState,
    api: &SearchApiConfig,
    key: &str,
    query: &str,
    count: u8,
    limit: u32,
) -> Result<Vec<Value>, String> {
    let base = if api.base_url.trim().is_empty() {
        "https://api.exa.ai"
    } else {
        api.base_url.trim()
    };
    let url = endpoint(base, "/search");
    let body = json!({
        "query": query,
        "numResults": count,
        "contents": { "text": { "maxCharacters": limit } }
    });
    let response = state
        .inner
        .http
        .post(&url)
        .header("x-api-key", key)
        .timeout(Duration::from_secs(45))
        .json(&body)
        .send()
        .await
        .map_err(|err| err.to_string())?;
    let status = response.status();
    let bytes = response.bytes().await.unwrap_or_default();
    if !status.is_success() {
        return Err(search_http_error(status, &bytes));
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    let mut out = Vec::new();
    if let Some(items) = value.get("results").and_then(Value::as_array) {
        for item in items.iter().take(count as usize) {
            let text = item.get("text").and_then(Value::as_str);
            let highlights = item
                .get("highlights")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n")
                });
            let snippet = highlights
                .as_deref()
                .filter(|value| !value.is_empty())
                .or(text)
                .unwrap_or_default();
            let content: String = text
                .unwrap_or_default()
                .chars()
                .take(limit as usize)
                .collect();
            out.push(normalize_result(
                item.get("title").cloned().unwrap_or(Value::Null),
                item.get("url").cloned().unwrap_or(Value::Null),
                Value::String(snippet.to_string()),
                Value::String(content),
            ));
        }
    }
    Ok(out)
}

async fn search_searxng(
    state: &AppState,
    api: &SearchApiConfig,
    query: &str,
    count: u8,
) -> Result<Vec<Value>, String> {
    let base = api.base_url.trim();
    if base.is_empty() {
        return Err("SearXNG 需要填写 Base URL".into());
    }
    let url = endpoint(base, "/search");
    let response = state
        .inner
        .http
        .get(&url)
        .query(&[("q", query), ("format", "json")])
        .timeout(Duration::from_secs(45))
        .send()
        .await
        .map_err(|err| err.to_string())?;
    let status = response.status();
    let bytes = response.bytes().await.unwrap_or_default();
    if !status.is_success() {
        return Err(search_http_error(status, &bytes));
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    let mut out = Vec::new();
    if let Some(items) = value.get("results").and_then(Value::as_array) {
        for item in items.iter().take(count as usize) {
            let content = item
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or_default();
            out.push(normalize_result(
                item.get("title").cloned().unwrap_or(Value::Null),
                item.get("url").cloned().unwrap_or(Value::Null),
                Value::String(content.to_string()),
                Value::String(content.to_string()),
            ));
        }
    }
    Ok(out)
}

fn api_key_order<'a>(state: &AppState, api: &'a SearchApiConfig) -> Vec<&'a str> {
    let keys: Vec<&str> = api
        .api_keys
        .iter()
        .map(String::as_str)
        .filter(|key| !key.trim().is_empty())
        .collect();
    if keys.len() <= 1 {
        return keys;
    }
    let start = {
        let mut cursors = state
            .inner
            .capabilities
            .search_cursors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let slot = cursors.entry(api.id.clone()).or_insert(0);
        let start = *slot % keys.len();
        *slot = slot.wrapping_add(1);
        start
    };
    (0..keys.len())
        .map(|offset| keys[(start + offset) % keys.len()])
        .collect()
}

async fn run_search_api(
    state: &AppState,
    api: &SearchApiConfig,
    query: &str,
    count: u8,
    limit: u32,
) -> Result<Vec<Value>, String> {
    if matches!(api.kind, SearchApiKind::Searxng) {
        return search_searxng(state, api, query, count).await;
    }
    let keys = api_key_order(state, api);
    if keys.is_empty() {
        return Err("未配置 API Key".into());
    }
    let mut last_error = String::new();
    for key in keys {
        let result = match api.kind {
            SearchApiKind::Tavily => search_tavily(state, api, key, query, count, limit).await,
            SearchApiKind::Brave => search_brave(state, api, key, query, count).await,
            SearchApiKind::Exa => search_exa(state, api, key, query, count, limit).await,
            SearchApiKind::Searxng => unreachable!(),
        };
        match result {
            Ok(items) if !items.is_empty() => return Ok(items),
            Ok(_) => last_error = "搜索 API 返回空结果".into(),
            Err(err) => last_error = err,
        }
    }
    Err(last_error)
}

fn pick_provider_search_model(
    providers: &[ProviderConfig],
    choice: &SearchProviderChoice,
) -> Option<(ProviderConfig, String)> {
    let candidates = capability_candidates(providers, "web_search");
    let wanted_provider = choice.provider_id().map(str::to_string);
    for (value, _) in candidates {
        let provider_id = value.split_once('/').map(|(id, _)| id).unwrap_or_default();
        let Some(provider) = providers
            .iter()
            .find(|provider| provider.enabled && provider.id == provider_id)
            .cloned()
        else {
            continue;
        };
        if provider.base_url.contains("/__plugin_bridge/") {
            continue;
        }
        if let Some(wanted) = &wanted_provider {
            if &provider.id != wanted {
                continue;
            }
        }
        return Some((provider, value));
    }
    None
}

fn extract_provider_search_value(protocol: Protocol, value: &Value) -> (String, Vec<String>) {
    let mut sources = Vec::new();
    let mut answer = String::new();
    match protocol {
        Protocol::Responses => {
            if let Some(text) = value.get("output_text").and_then(Value::as_str) {
                answer = text.to_string();
            }
            if let Some(output) = value.get("output").and_then(Value::as_array) {
                for item in output {
                    if let Some(content) = item.get("content").and_then(Value::as_array) {
                        for part in content {
                            if let Some(text) = part.get("text").and_then(Value::as_str) {
                                if answer.is_empty() {
                                    answer = text.to_string();
                                }
                            }
                            if let Some(annotations) =
                                part.get("annotations").and_then(Value::as_array)
                            {
                                for annotation in annotations {
                                    if let Some(url) = annotation
                                        .get("url")
                                        .or_else(|| annotation.pointer("/url_citation/url"))
                                        .and_then(Value::as_str)
                                    {
                                        if !sources.contains(&url.to_string()) {
                                            sources.push(url.to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Protocol::Anthropic => {
            if let Some(content) = value.get("content").and_then(Value::as_array) {
                for block in content {
                    match block.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(text) = block.get("text").and_then(Value::as_str) {
                                if !answer.is_empty() {
                                    answer.push('\n');
                                }
                                answer.push_str(text);
                            }
                            if let Some(citations) =
                                block.get("citations").and_then(Value::as_array)
                            {
                                for citation in citations {
                                    if let Some(url) = citation.get("url").and_then(Value::as_str) {
                                        if !sources.contains(&url.to_string()) {
                                            sources.push(url.to_string());
                                        }
                                    }
                                }
                            }
                        }
                        Some("web_search_tool_result") => {
                            if let Some(results) = block.get("content").and_then(Value::as_array) {
                                for item in results {
                                    if let Some(url) = item.get("url").and_then(Value::as_str) {
                                        if !sources.contains(&url.to_string()) {
                                            sources.push(url.to_string());
                                            let title = item
                                                .get("title")
                                                .and_then(Value::as_str)
                                                .unwrap_or(url);
                                            if !answer.is_empty() {
                                                answer.push('\n');
                                            }
                                            answer.push_str(&format!("[{title}]({url})"));
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        Protocol::Gemini => {
            if let Some(parts) = value
                .pointer("/candidates/0/content/parts")
                .and_then(Value::as_array)
            {
                for part in parts {
                    if let Some(text) = part.get("text").and_then(Value::as_str) {
                        if !answer.is_empty() {
                            answer.push('\n');
                        }
                        answer.push_str(text);
                    }
                }
            }
            if let Some(grounding) = value
                .pointer("/candidates/0/groundingMetadata/groundingChunks")
                .and_then(Value::as_array)
            {
                for chunk in grounding {
                    if let Some(url) = chunk.pointer("/web/uri").and_then(Value::as_str) {
                        if !sources.contains(&url.to_string()) {
                            sources.push(url.to_string());
                        }
                    }
                }
            }
        }
        Protocol::OpenAi => {}
    }
    (answer, sources)
}

async fn search_with_provider(
    state: &AppState,
    cfg: &AppConfig,
    choice: &SearchProviderChoice,
    query: &str,
) -> Result<Option<Value>, String> {
    if matches!(choice, SearchProviderChoice::Off) {
        return Ok(None);
    }
    let providers = all_providers(state, cfg).await;
    let Some((provider, value)) = pick_provider_search_model(&providers, choice) else {
        if let SearchProviderChoice::Provider(id) = choice {
            return Err(format!("供应商「{id}」没有标记为 web_search 的可用模型"));
        }
        return Ok(None);
    };
    if provider.protocol == Protocol::OpenAi {
        return Ok(None);
    }
    let resolved = resolve_model(
        state,
        cfg,
        &providers,
        &CapabilityTarget::Model(value.clone()),
        "web_search",
        "代搜供应商",
    )
    .await
    .map_err(|err| err.message)?;
    let base = provider_media_base(&resolved.provider).map_err(|err| err.message)?;
    let headers = provider_auth_headers(state, &resolved.provider);
    let (url, body) = match resolved.provider.protocol {
        Protocol::Responses => (
            endpoint(base, "/responses"),
            json!({
                "model": resolved.target.upstream_model,
                "input": query,
                "stream": false,
                "tools": [{ "type": "web_search" }]
            }),
        ),
        Protocol::Anthropic => (
            if base.trim_end_matches('/').ends_with("/v1") {
                format!("{}/messages", base.trim_end_matches('/'))
            } else {
                format!("{}/v1/messages", base.trim_end_matches('/'))
            },
            json!({
                "model": resolved.target.upstream_model,
                "max_tokens": 2048,
                "stream": false,
                "messages": [{ "role": "user", "content": query }],
                "tools": [{ "type": "web_search_20250305", "name": "web_search", "max_uses": 1 }]
            }),
        ),
        Protocol::Gemini => (
            format!(
                "{}/models/{}:generateContent",
                if base.trim_end_matches('/').ends_with("/v1beta")
                    || base.trim_end_matches('/').ends_with("/v1")
                {
                    base.trim_end_matches('/').to_string()
                } else {
                    format!("{}/v1beta", base.trim_end_matches('/'))
                },
                resolved.target.upstream_model.trim_start_matches("models/")
            ),
            json!({
                "contents": [{ "parts": [{ "text": query }] }],
                "tools": [{ "google_search": {} }]
            }),
        ),
        Protocol::OpenAi => unreachable!(),
    };
    let mut request = state
        .inner
        .http
        .post(&url)
        .timeout(Duration::from_secs(90))
        .json(&body);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let response = request.send().await.map_err(|err| err.to_string())?;
    let status = response.status();
    let bytes = response.bytes().await.unwrap_or_default();
    if !status.is_success() {
        return Err(search_http_error(status, &bytes));
    }
    let payload: Value = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    let (answer, sources) = extract_provider_search_value(resolved.provider.protocol, &payload);
    if answer.trim().is_empty() && sources.is_empty() {
        return Ok(None);
    }
    let mut results = Vec::new();
    if !sources.is_empty() {
        for url in &sources {
            results.push(json!({
                "title": url,
                "url": url,
                "snippet": answer.chars().take(600).collect::<String>(),
                "content": answer.chars().take(4096).collect::<String>(),
            }));
        }
    } else {
        results.push(json!({
            "title": "代搜供应商结果",
            "url": "",
            "snippet": answer.chars().take(600).collect::<String>(),
            "content": answer.chars().take(4096).collect::<String>(),
        }));
    }
    Ok(Some(json!({
        "query": query,
        "source": "provider",
        "provider": resolved.provider.id,
        "model": resolved.value,
        "answer": answer,
        "results": results,
    })))
}

pub(crate) async fn web_search(
    state: &AppState,
    cfg: &AppConfig,
    query: &str,
    count: Option<u8>,
) -> Result<Value, CapError> {
    let query = query.trim();
    if query.is_empty() {
        return Err(CapError::bad_request("搜索关键词不能为空"));
    }
    let count = count
        .unwrap_or(cfg.capabilities.search.result_count)
        .clamp(1, 20);
    let limit = cfg.capabilities.search.web_content_limit;
    let prefer = cfg.capabilities.search.prefer;
    let choice = cfg.capabilities.search.provider.clone();
    let allow_native = cfg.capabilities.search.native_models == NativeSearchMode::Native;
    let provider_allowed = allow_native && !matches!(choice, SearchProviderChoice::Off);
    let mut errors = Vec::new();

    // Provider-native search first when requested and allowed by the native/proxy mode.
    if prefer == SearchPreference::ProviderFirst && provider_allowed {
        match search_with_provider(state, cfg, &choice, query).await {
            Ok(Some(value)) => return Ok(value),
            Ok(None) => {}
            Err(err) => errors.push(format!("代搜供应商：{err}")),
        }
    }

    let mut api_errors = Vec::new();
    for api in cfg
        .capabilities
        .search
        .apis
        .iter()
        .filter(|api| api.enabled)
    {
        match run_search_api(state, api, query, count, limit).await {
            Ok(results) => {
                return Ok(json!({
                    "query": query,
                    "source": "api",
                    "api": api.name,
                    "kind": api.kind,
                    "results": results,
                }));
            }
            Err(err) => api_errors.push(format!("{}：{err}", api.name)),
        }
    }
    errors.extend(api_errors);

    if prefer == SearchPreference::ApiFirst && provider_allowed {
        match search_with_provider(state, cfg, &choice, query).await {
            Ok(Some(value)) => return Ok(value),
            Ok(None) => {}
            Err(err) => errors.push(format!("代搜供应商：{err}")),
        }
    }

    if cfg.capabilities.search.apis.iter().all(|api| !api.enabled) && errors.is_empty() {
        return Err(CapError::unavailable(if allow_native {
            "联网搜索未配置：请添加搜索 API，或为支持联网搜索的供应商模型标记 web_search 能力"
        } else {
            "联网搜索未配置：当前为 AgentX 代搜模式，请至少启用一个搜索 API"
        }));
    }
    Err(CapError::bad_gateway(format!(
        "联网搜索失败：{}",
        if errors.is_empty() {
            "没有可用的搜索来源".to_string()
        } else {
            errors.join("；")
        }
    )))
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || v4.is_multicast())
        }
        IpAddr::V6(v6) => {
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
                || v6.is_multicast())
        }
    }
}

async fn validate_public_url(raw: &str) -> Result<reqwest::Url, CapError> {
    let url =
        reqwest::Url::parse(raw.trim()).map_err(|_| CapError::bad_request("网页地址格式无效"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(CapError::bad_request("web_fetch 仅支持 http/https 地址"));
    }
    let Some(host) = url.host_str() else {
        return Err(CapError::bad_request("网页地址缺少主机名"));
    };
    let host_lower = host.to_ascii_lowercase();
    if host_lower == "localhost"
        || host_lower.ends_with(".localhost")
        || host_lower.ends_with(".local")
    {
        return Err(CapError::forbidden("web_fetch 不允许访问本机或局域网地址"));
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if !is_public_ip(ip) {
            return Err(CapError::forbidden(
                "web_fetch 不允许访问本机、内网或保留地址",
            ));
        }
        return Ok(url);
    }
    let port = url.port_or_known_default().unwrap_or(80);
    let resolved = tokio::net::lookup_host((host, port))
        .await
        .map_err(|err| CapError::bad_gateway(format!("解析域名失败：{err}")))?;
    let mut any_public = false;
    for addr in resolved {
        if !is_public_ip(addr.ip()) {
            return Err(CapError::forbidden("web_fetch 不允许访问解析到内网的地址"));
        }
        any_public = true;
    }
    if !any_public {
        return Err(CapError::bad_gateway("域名没有可用地址"));
    }
    Ok(url)
}

fn html_to_text(html: &str) -> String {
    let cleaned =
        regex::Regex::new(r"(?is)<(script|style|noscript)[^>]*>.*?</(script|style|noscript)>")
            .map(|re| re.replace_all(html, " ").to_string())
            .unwrap_or_else(|_| html.to_string());
    let stripped = regex::Regex::new(r"(?s)<[^>]+>")
        .map(|re| re.replace_all(&cleaned, " ").to_string())
        .unwrap_or(cleaned);
    let decoded = stripped
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    regex::Regex::new(r"\s+")
        .map(|re| re.replace_all(&decoded, " ").trim().to_string())
        .unwrap_or_else(|_| decoded.trim().to_string())
}

fn extract_title(html: &str) -> Option<String> {
    let re = regex::Regex::new(r"(?is)<title[^>]*>(.*?)</title>").ok()?;
    let captures = re.captures(html)?;
    let title = html_to_text(captures.get(1)?.as_str());
    (!title.is_empty()).then_some(title)
}

const MAX_FETCH_REDIRECTS: usize = 5;

pub(crate) async fn web_fetch(
    state: &AppState,
    cfg: &AppConfig,
    raw_url: &str,
) -> Result<Value, CapError> {
    let _ = state;
    // Follow redirects manually so every hop is re-validated against the
    // public-address policy instead of letting reqwest follow into loopback.
    let client = crate::build_no_redirect_client(&cfg.preferences)
        .map_err(|err| CapError::bad_gateway(format!("初始化网页请求客户端失败：{err}")))?;
    let mut url = validate_public_url(raw_url).await?;
    let mut redirects = 0usize;
    let response = loop {
        let response = client
            .get(url.clone())
            .header("User-Agent", "AgentX/0.1")
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|err| CapError::bad_gateway(format!("读取网页失败：{err}")))?;
        let status = response.status();
        if !status.is_redirection() || status == reqwest::StatusCode::NOT_MODIFIED {
            break response;
        }
        if redirects >= MAX_FETCH_REDIRECTS {
            return Err(CapError::bad_gateway("网页重定向次数过多"));
        }
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| CapError::bad_gateway("网页重定向缺少目标地址"))?;
        let next = url
            .join(location)
            .map_err(|_| CapError::bad_gateway("网页重定向地址无效"))?;
        url = validate_public_url(next.as_str()).await?;
        redirects += 1;
    };
    let status = response.status();
    if !status.is_success() {
        return Err(CapError::bad_gateway(format!("读取网页失败 HTTP {status}")));
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("text/plain")
        .to_string();
    if let Some(len) = response.content_length() {
        if len as usize > MAX_FETCH_BYTES {
            return Err(CapError::bad_gateway("网页内容超过 5MB 限制"));
        }
    }
    use futures_util::StreamExt;
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|err| CapError::bad_gateway(format!("读取网页失败：{err}")))?;
        if bytes.len() + chunk.len() > MAX_FETCH_BYTES {
            return Err(CapError::bad_gateway("网页内容超过 5MB 限制"));
        }
        bytes.extend_from_slice(&chunk);
    }
    let raw = String::from_utf8_lossy(&bytes);
    let is_html = content_type.contains("html") || raw.to_ascii_lowercase().contains("<html");
    let title = is_html.then(|| extract_title(&raw)).flatten();
    let text = if is_html {
        html_to_text(&raw)
    } else {
        raw.to_string()
    };
    let limit = cfg.capabilities.search.web_content_limit as usize;
    let text: String = text.chars().take(limit * 4).collect();
    Ok(json!({
        "url": url.to_string(),
        "contentType": content_type,
        "title": title,
        "text": text,
    }))
}

pub async fn search_endpoint(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, CapError> {
    let cfg = state.config_snapshot().await;
    let query = body
        .get("query")
        .or_else(|| body.get("q"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let count = body
        .get("count")
        .or_else(|| body.get("max_results"))
        .and_then(Value::as_u64)
        .map(|value| value.min(20) as u8);
    let result = web_search(&state, &cfg, query, count).await?;
    Ok(Json(result))
}

pub async fn firecrawl_search(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, CapError> {
    let cfg = state.config_snapshot().await;
    let query = body
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let count = body
        .get("limit")
        .and_then(Value::as_u64)
        .map(|v| v.min(20) as u8);
    let result = web_search(&state, &cfg, query, count).await?;
    let mut data = Vec::new();
    if let Some(items) = result.get("results").and_then(Value::as_array) {
        for item in items {
            data.push(json!({
                "url": item.get("url").cloned().unwrap_or(Value::Null),
                "title": item.get("title").cloned().unwrap_or(Value::Null),
                "description": item.get("snippet").cloned().unwrap_or(Value::Null),
            }));
        }
    }
    Ok(Json(json!({ "success": true, "data": data })))
}
