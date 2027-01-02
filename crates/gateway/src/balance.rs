//! Reads API-key provider balances from relay panels.
//!
//! Covered relays answer a key-scoped usage query:
//! - sub2api: `GET {origin}/v1/usage` → `remaining` / `balance` in USD
//! - new-api / one-api: `GET {origin}/api/usage/token` → quota where $1 = 500000 units
//!
//! Only relay panels expose these endpoints; official vendor APIs simply miss.
//! Results (including misses) are cached per provider, origin and key so the
//! provider list polling never fans out to relays on every tick.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use agentx_config::{AuthMode, ProviderConfig};
use reqwest::header::{HeaderName, HeaderValue, ACCEPT, AUTHORIZATION};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;

/// new-api stores quota as an integer where $1 = 500000 units.
const NEW_API_QUOTA_PER_DOLLAR: f64 = 500_000.0;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const FOUND_TTL: Duration = Duration::from_secs(120);
const MISS_TTL: Duration = Duration::from_secs(600);
const DOWN_TTL: Duration = Duration::from_secs(60);

/// Balance of one provider, exposed over the management API.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderBalance {
    pub amount_usd: f64,
    /// Relay API that answered: `new-api` or `sub2api`.
    pub source: String,
    pub updated_at_ms: i64,
}

struct CachedBalance {
    balance: Option<ProviderBalance>,
    until: Instant,
}

/// Cached balance lookups for the lifetime of the gateway.
#[derive(Default)]
pub(crate) struct BalanceCache {
    entries: Mutex<HashMap<String, CachedBalance>>,
}

#[derive(Clone)]
struct Pending {
    provider_id: String,
    cache_key: String,
    origins: Vec<String>,
    api_key: String,
    provider: ProviderConfig,
}

enum Lookup {
    Found { amount: f64, source: &'static str },
    NotFound { reached: bool },
}

/// Queries and caches balances for every API-key provider that has a key.
pub(crate) async fn provider_balances(
    cache: &BalanceCache,
    http: &Client,
    providers: &[ProviderConfig],
) -> HashMap<String, ProviderBalance> {
    let mut out = HashMap::new();
    let mut pending = Vec::new();
    let now = Instant::now();
    {
        let entries = cache
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for provider in providers {
            let Some((cache_key, origins, api_key)) = balance_target(provider) else {
                continue;
            };
            match entries.get(&cache_key) {
                Some(entry) if entry.until > now => {
                    if let Some(balance) = &entry.balance {
                        out.insert(provider.id.clone(), balance.clone());
                    }
                }
                _ => pending.push(Pending {
                    provider_id: provider.id.clone(),
                    cache_key,
                    origins,
                    api_key,
                    provider: provider.clone(),
                }),
            }
        }
    }
    if pending.is_empty() {
        return out;
    }

    let lookups = pending.into_iter().map(|job| {
        let http = http.clone();
        async move {
            let result = lookup(&http, &job).await;
            (job, result)
        }
    });
    let results = futures_util::future::join_all(lookups).await;
    let updated_at_ms = crate::now_ms();
    let mut entries = cache
        .entries
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (job, result) in results {
        let (balance, ttl) = match result {
            Lookup::Found { amount, source } => (
                Some(ProviderBalance {
                    amount_usd: amount,
                    source: source.to_string(),
                    updated_at_ms,
                }),
                FOUND_TTL,
            ),
            Lookup::NotFound { reached } => {
                (None, if reached { MISS_TTL } else { DOWN_TTL })
            }
        };
        if let Some(value) = &balance {
            out.insert(job.provider_id.clone(), value.clone());
        }
        entries.insert(
            job.cache_key,
            CachedBalance {
                balance,
                until: Instant::now() + ttl,
            },
        );
    }
    out
}

/// Cache key, origins to probe and the key to ask with, for API-key providers.
fn balance_target(provider: &ProviderConfig) -> Option<(String, Vec<String>, String)> {
    if provider.auth_mode != AuthMode::ApiKey {
        return None;
    }
    let api_key = provider
        .api_keys
        .iter()
        .map(|key| key.trim())
        .find(|key| !key.is_empty())?
        .to_string();
    let origins = provider_origins(provider);
    if origins.is_empty() {
        return None;
    }

    // Key and custom headers are hashed so edits invalidate the cached answer
    // without keeping credentials in the cache key.
    let mut headers: Vec<String> = provider
        .headers
        .iter()
        .map(|(name, value)| format!("{}:{}", name.to_lowercase(), value.trim()))
        .collect();
    headers.sort();
    let mut hasher = Sha256::new();
    hasher.update(api_key.as_bytes());
    for header in headers {
        hasher.update(b"\0");
        hasher.update(header.as_bytes());
    }
    let digest = format!("{:x}", hasher.finalize());
    let cache_key = format!(
        "{}\n{}\n{}",
        provider.id,
        origins.join(" "),
        &digest[..24]
    );
    Some((cache_key, origins, api_key))
}

/// Scheme + host origins of every configured base URL, deduplicated in order.
fn provider_origins(provider: &ProviderConfig) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let bases = std::iter::once(&provider.base_url).chain(provider.base_urls.values());
    for raw in bases {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(url) = Url::parse(trimmed) else {
            continue;
        };
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            continue;
        }
        let origin = url.origin().ascii_serialization();
        if !out.contains(&origin) {
            out.push(origin);
        }
    }
    out
}

async fn lookup(http: &Client, job: &Pending) -> Lookup {
    let mut reached = false;
    for origin in &job.origins {
        // sub2api first, then new-api, matching how Magpie probes hand-added relays.
        let (ok, body) =
            fetch_json(http, &format!("{origin}/v1/usage"), &job.provider, &job.api_key).await;
        reached |= ok;
        if let Some(body) = body {
            if let Some(amount) = parse_sub2api_balance(&body) {
                return Lookup::Found {
                    amount,
                    source: "sub2api",
                };
            }
        }

        let (ok, body) = fetch_json(
            http,
            &format!("{origin}/api/usage/token"),
            &job.provider,
            &job.api_key,
        )
        .await;
        reached |= ok;
        if let Some(body) = body {
            match parse_new_api_balance(&body) {
                Ok(Some(amount)) => {
                    return Lookup::Found {
                        amount,
                        source: "new-api",
                    };
                }
                Ok(None) => {}
                Err(message) => {
                    tracing::debug!(provider = %job.provider_id, %message, "中转站余额不可读");
                }
            }
        }
    }
    Lookup::NotFound { reached }
}

/// Asks one relay endpoint. Returns whether the host answered at all and its
/// JSON body when the reply was a 200 carrying JSON.
async fn fetch_json(
    http: &Client,
    url: &str,
    provider: &ProviderConfig,
    api_key: &str,
) -> (bool, Option<Value>) {
    let mut request = http
        .get(url)
        .timeout(REQUEST_TIMEOUT)
        .header(AUTHORIZATION, format!("Bearer {api_key}"))
        .header(ACCEPT, "application/json");
    for (name, value) in &provider.headers {
        let Ok(header_name) = HeaderName::from_bytes(name.trim().as_bytes()) else {
            continue;
        };
        let Ok(header_value) = HeaderValue::from_str(value.trim()) else {
            continue;
        };
        request = request.header(header_name, header_value);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(_) => return (false, None),
    };
    if response.status() != reqwest::StatusCode::OK {
        return (true, None);
    }
    let bytes = match response.bytes().await {
        Ok(bytes) => bytes,
        Err(_) => return (true, None),
    };
    (true, serde_json::from_slice(&bytes).ok())
}

fn amount_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64().filter(|v| v.is_finite()),
        Value::String(text) => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite()),
        _ => None,
    }
}

/// Parses sub2api's `/v1/usage` reply. `None` means the reply is not a wallet
/// balance (a subscription plan's remaining or a non-sub2api reply).
pub(crate) fn parse_sub2api_balance(body: &Value) -> Option<f64> {
    let object = body.as_object()?;
    if object.get("isValid").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    if let Some(balance) = object.get("balance").and_then(amount_number) {
        return Some(balance);
    }
    let remaining = object.get("remaining").and_then(amount_number)?;
    // An unrestricted key on a subscription group reports the least window
    // left (often -1) as "remaining"; that is not a wallet balance.
    let is_subscription = object.get("mode").and_then(Value::as_str) == Some("unrestricted")
        && object
            .get("subscription")
            .is_some_and(Value::is_object);
    if is_subscription || remaining < 0.0 {
        None
    } else {
        Some(remaining)
    }
}

/// Parses new-api / one-api's `/api/usage/token` reply.
///
/// `Ok(None)` means the JSON is not a token-usage reply; `Err` is a recognised
/// refusal or a key whose quota cannot be told (unlimited without user quota).
pub(crate) fn parse_new_api_balance(body: &Value) -> Result<Option<f64>, String> {
    if let Some(false) = body.get("success").and_then(Value::as_bool) {
        let message = body
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        return Err(if message.is_empty() {
            "中转站拒绝了余额查询".to_string()
        } else {
            format!("中转站拒绝了余额查询：{message}")
        });
    }
    let Some(data) = body.get("data").and_then(Value::as_object) else {
        return Ok(None);
    };
    let looks_like_usage = data.contains_key("total_available")
        || data.contains_key("unlimited_quota")
        || data.contains_key("user_quota")
        || data.get("object").and_then(Value::as_str) == Some("token_usage");
    if !looks_like_usage {
        return Ok(None);
    }

    let unlimited = data
        .get("unlimited_quota")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if unlimited {
        let Some(user_quota) = data.get("user_quota").and_then(Value::as_object) else {
            return Err("密钥为无限额度，且中转站未返回账户可用额度".to_string());
        };
        let wallet = user_quota
            .get("total_available")
            .and_then(amount_number);
        let plan = user_quota
            .get("subscription_available")
            .and_then(amount_number);
        let total = match (wallet, plan) {
            (Some(wallet), Some(plan)) => Some(wallet + plan),
            (Some(wallet), None) => Some(wallet),
            (None, Some(plan)) => Some(plan),
            (None, None) => None,
        };
        return match total {
            Some(quota) => Ok(Some(quota / NEW_API_QUOTA_PER_DOLLAR)),
            None => Err("密钥为无限额度，且中转站未返回账户可用额度".to_string()),
        };
    }

    match data.get("total_available").and_then(amount_number) {
        Some(quota) => Ok(Some(quota / NEW_API_QUOTA_PER_DOLLAR)),
        None => Err("余额响应缺少可用额度字段".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_new_api_key_quota_in_dollars() {
        let body = json!({
            "code": true,
            "message": "ok",
            "data": {
                "object": "token_usage",
                "total_granted": 1200000000i64,
                "total_used": 105560000i64,
                "total_available": 1094440000i64,
                "unlimited_quota": false
            }
        });
        let amount = parse_new_api_balance(&body).unwrap().unwrap();
        assert!((amount - 2188.88).abs() < 1e-6);
    }

    #[test]
    fn unlimited_key_falls_back_to_account_quota() {
        let wallet_only = json!({
            "code": true,
            "data": {
                "object": "token_usage",
                "total_available": -2000000i64,
                "unlimited_quota": true,
                "user_quota": { "total_available": 9000000i64 }
            }
        });
        let amount = parse_new_api_balance(&wallet_only).unwrap().unwrap();
        assert!((amount - 18.0).abs() < 1e-6);

        let with_plan = json!({
            "code": true,
            "data": {
                "unlimited_quota": true,
                "user_quota": { "total_available": 5000000i64, "subscription_available": 2500000i64 }
            }
        });
        let amount = parse_new_api_balance(&with_plan).unwrap().unwrap();
        assert!((amount - 15.0).abs() < 1e-6);
    }

    #[test]
    fn unlimited_key_without_user_quota_reports_error() {
        let body = json!({
            "code": true,
            "data": { "unlimited_quota": true, "total_available": 123 }
        });
        assert!(parse_new_api_balance(&body).is_err());
    }

    #[test]
    fn new_api_refusal_and_foreign_reply() {
        let refusal = json!({ "success": false, "message": "无权进行此操作" });
        assert!(parse_new_api_balance(&refusal)
            .unwrap_err()
            .contains("无权进行此操作"));

        let foreign = json!({ "object": "list", "data": [{"id": "m"}] });
        assert_eq!(parse_new_api_balance(&foreign).unwrap(), None);
    }

    #[test]
    fn reads_sub2api_wallet_and_skips_subscription_plans() {
        let wallet = json!({ "mode": "quota_limited", "remaining": 230.82 });
        assert_eq!(parse_sub2api_balance(&wallet), Some(230.82));

        let with_balance = json!({
            "mode": "unrestricted",
            "remaining": 10,
            "balance": 88.5,
            "subscription": { "daily_limit_usd": 5 }
        });
        assert_eq!(parse_sub2api_balance(&with_balance), Some(88.5));

        let plan = json!({
            "mode": "unrestricted",
            "remaining": 42.5,
            "subscription": { "daily_limit_usd": 5 }
        });
        assert_eq!(parse_sub2api_balance(&plan), None);

        let unlimited_plan = json!({ "mode": "unrestricted", "remaining": -1 });
        assert_eq!(parse_sub2api_balance(&unlimited_plan), None);
    }

    #[test]
    fn origins_are_derived_from_all_bases() {
        let provider = ProviderConfig {
            id: "relay".into(),
            name: "Relay".into(),
            protocol: agentx_core::Protocol::OpenAi,
            base_url: "https://relay.example.com/v1".into(),
            base_urls: HashMap::from([
                ("openai".into(), "https://relay.example.com/v1".into()),
                ("anthropic".into(), "https://relay.example.com/anthropic".into()),
                ("gemini".into(), "http://127.0.0.1:8080/v1beta".into()),
            ]),
            auth_mode: AuthMode::ApiKey,
            subscription_kind: None,
            api_keys: vec!["sk-test".into()],
            accounts: vec![],
            models: vec![],
            available_models: vec![],
            model_map: HashMap::new(),
            model_settings: HashMap::new(),
            enabled: true,
            accent: "#6E73F7".into(),
            headers: HashMap::new(),
            extra_body: HashMap::new(),
            client_identity: Default::default(),
        };
        let origins = provider_origins(&provider);
        assert_eq!(
            origins,
            vec!["https://relay.example.com", "http://127.0.0.1:8080"]
        );
    }
}
