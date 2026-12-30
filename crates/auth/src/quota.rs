//! Reads subscription quota windows from Claude and ChatGPT endpoints.

use std::time::Duration;

use reqwest::header::{ACCEPT, USER_AGENT};
use reqwest::Client;
use serde_json::Value;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::oauth::{codex_headers, send_json};
use crate::{
    now_ms, AccountQuota, AccountTokens, AuthEndpoints, AuthError, QuotaWindow, SubscriptionKind,
};

pub async fn fetch_quota(
    client: &Client,
    endpoints: &AuthEndpoints,
    kind: SubscriptionKind,
    tokens: &AccountTokens,
) -> Result<AccountQuota, AuthError> {
    match kind {
        SubscriptionKind::ClaudeCode => fetch_claude_quota(client, endpoints, tokens).await,
        SubscriptionKind::Codex => fetch_codex_quota(client, endpoints, tokens).await,
    }
}

async fn fetch_claude_quota(
    client: &Client,
    endpoints: &AuthEndpoints,
    tokens: &AccountTokens,
) -> Result<AccountQuota, AuthError> {
    let request = client
        .get(&endpoints.claude_usage_url)
        .header(USER_AGENT, "claude-cli/2.1.0 (external, cli)")
        .header(ACCEPT, "application/json")
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("anthropic-version", "2023-06-01")
        .bearer_auth(&tokens.access_token)
        .timeout(Duration::from_secs(15));
    let payload = send_json(request, "读取 Claude 账号配额").await?;
    Ok(parse_claude_usage(&payload, now_ms()))
}

async fn fetch_codex_quota(
    client: &Client,
    endpoints: &AuthEndpoints,
    tokens: &AccountTokens,
) -> Result<AccountQuota, AuthError> {
    let mut builder = codex_headers(
        client
            .get(&endpoints.codex_usage_url)
            .bearer_auth(&tokens.access_token)
            .timeout(Duration::from_secs(15)),
    );
    if let Some(account_id) = tokens.account_id.as_deref().filter(|s| !s.is_empty()) {
        builder = builder.header("chatgpt-account-id", account_id);
    }
    let payload = send_json(builder, "读取 Codex 账号配额").await?;
    Ok(parse_codex_usage(&payload, now_ms()))
}

pub fn parse_claude_usage(payload: &Value, now: i64) -> AccountQuota {
    let known = [
        ("five_hour", "5 小时"),
        ("seven_day", "7 天"),
        ("seven_day_opus", "7 天 · Opus"),
        ("seven_day_sonnet", "7 天 · Sonnet"),
        ("seven_day_overage_included", "7 天 · Fable"),
    ];
    let mut windows = Vec::new();
    for (id, label) in known {
        let Some(entry) = payload.get(id).filter(|value| value.is_object()) else {
            continue;
        };
        let used_percent = entry
            .get("utilization")
            .or_else(|| entry.get("used_percent"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            .clamp(0.0, 100.0);
        let resets_at_ms = entry.get("resets_at").and_then(parse_reset_value);
        windows.push(QuotaWindow {
            id: id.to_string(),
            label: label.to_string(),
            used_percent,
            resets_at_ms,
        });
    }
    let plan = payload
        .get("plan")
        .or_else(|| payload.get("subscription_type"))
        .and_then(Value::as_str)
        .map(str::to_string);
    AccountQuota {
        fetched_at_ms: now,
        windows,
        plan,
        credits_balance: None,
    }
}

pub fn parse_codex_usage(payload: &Value, now: i64) -> AccountQuota {
    let plan = payload
        .get("plan_type")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut windows = Vec::new();
    if let Some(rate_limit) = payload.get("rate_limit") {
        for (id, key) in [
            ("primary", "primary_window"),
            ("secondary", "secondary_window"),
        ] {
            let Some(window) = rate_limit.get(key).filter(|value| value.is_object()) else {
                continue;
            };
            let limit_seconds = window
                .get("limit_window_seconds")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let used_percent = window
                .get("used_percent")
                .or_else(|| window.get("utilization"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                .clamp(0.0, 100.0);
            let resets_at_ms = window
                .get("reset_at")
                .and_then(parse_reset_value)
                .or_else(|| {
                    window
                        .get("reset_after_seconds")
                        .and_then(Value::as_i64)
                        .map(|secs| now.saturating_add(secs.saturating_mul(1000)))
                });
            windows.push(QuotaWindow {
                id: id.to_string(),
                label: window_label(limit_seconds),
                used_percent,
                resets_at_ms,
            });
        }
    }
    let credits_balance = payload.get("credits").and_then(|credits| {
        if credits
            .get("unlimited")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Some("无限".to_string());
        }
        match credits.get("balance") {
            Some(Value::String(text)) if !text.trim().is_empty() => Some(text.trim().to_string()),
            Some(Value::Number(number)) => Some(number.to_string()),
            _ => None,
        }
    });
    AccountQuota {
        fetched_at_ms: now,
        windows,
        plan,
        credits_balance,
    }
}

fn window_label(seconds: u64) -> String {
    if seconds == 0 {
        return "额度窗口".to_string();
    }
    if seconds % 86_400 == 0 {
        return format!("{} 天", seconds / 86_400);
    }
    if seconds % 3_600 == 0 {
        return format!("{} 小时", seconds / 3_600);
    }
    format!("{} 分钟", (seconds / 60).max(1))
}

fn parse_reset_value(value: &Value) -> Option<i64> {
    if let Some(number) = value.as_i64() {
        return Some(if number > 10_000_000_000 {
            number
        } else {
            number.saturating_mul(1000)
        });
    }
    if let Some(text) = value.as_str() {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        if let Ok(parsed) = OffsetDateTime::parse(text, &Rfc3339) {
            return Some((parsed.unix_timestamp_nanos() / 1_000_000) as i64);
        }
        if let Ok(number) = text.parse::<i64>() {
            return Some(if number > 10_000_000_000 {
                number
            } else {
                number.saturating_mul(1000)
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_claude_usage_windows() {
        let payload = json!({
            "five_hour": { "utilization": 42.5, "resets_at": "2026-12-30T12:00:00Z" },
            "seven_day": { "utilization": 12.0, "resets_at": "2027-01-05T00:00:00+00:00" },
            "seven_day_opus": null
        });
        let quota = parse_claude_usage(&payload, 1_000);
        assert_eq!(quota.windows.len(), 2);
        assert_eq!(quota.windows[0].label, "5 小时");
        assert_eq!(quota.windows[0].used_percent, 42.5);
        assert!(quota.windows[0].resets_at_ms.is_some());
        assert_eq!(quota.windows[1].label, "7 天");
    }

    #[test]
    fn parses_codex_usage_windows_and_credits() {
        let payload = json!({
            "plan_type": "pro",
            "rate_limit": {
                "primary_window": {
                    "used_percent": 15,
                    "limit_window_seconds": 18000,
                    "reset_after_seconds": 600
                },
                "secondary_window": {
                    "used_percent": 63,
                    "limit_window_seconds": 604800,
                    "reset_at": 1_800_000_000
                }
            },
            "credits": { "has_credits": true, "balance": "12.5" }
        });
        let quota = parse_codex_usage(&payload, 10_000);
        assert_eq!(quota.plan.as_deref(), Some("pro"));
        assert_eq!(quota.windows.len(), 2);
        assert_eq!(quota.windows[0].label, "5 小时");
        assert_eq!(quota.windows[0].used_percent, 15.0);
        assert_eq!(quota.windows[0].resets_at_ms, Some(610_000));
        assert_eq!(quota.windows[1].label, "7 天");
        assert_eq!(quota.windows[1].resets_at_ms, Some(1_800_000_000_000));
        assert_eq!(quota.credits_balance.as_deref(), Some("12.5"));
    }
}
