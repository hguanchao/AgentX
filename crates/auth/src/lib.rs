//! Subscription OAuth kernel for AgentX (Claude Code and Codex).
//!
//! This crate is deliberately independent from axum, Tauri and the provider
//! configuration model. It owns OAuth flows, token refresh, quota parsing and
//! the encrypted credential vault; the gateway orchestrates account metadata.

mod oauth;
mod quota;
mod vault;

pub use oauth::{
    claude_authorize_url, codex_exchange_code, codex_poll_device, codex_start_device,
    exchange_claude_code, fetch_claude_identity, generate_pkce, normalize_claude_code,
    refresh_token, AccountIdentity, AccountTokens, AuthEndpoints, CodexDeviceAuthorization,
    CodexDeviceStart, PkcePair, TokenGrant, CLAUDE_CLIENT_ID, CODEX_CLIENT_ID,
};
pub use quota::{fetch_quota, parse_claude_usage, parse_codex_usage};
pub use vault::CredentialVault;

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Subscription vendor family supported by AgentX P1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SubscriptionKind {
    #[default]
    ClaudeCode,
    Codex,
}

impl SubscriptionKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
        }
    }
}

impl std::str::FromStr for SubscriptionKind {
    type Err = String;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        match input.trim().to_ascii_lowercase().as_str() {
            "claudecode" | "claude_code" | "claude-code" | "claude" => Ok(Self::ClaudeCode),
            "codex" | "chatgpt" => Ok(Self::Codex),
            other => Err(format!("unsupported subscription kind `{other}`")),
        }
    }
}

/// Authentication health of a subscription account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountStatus {
    #[default]
    Active,
    NeedsReauth,
    RateLimited,
    Error,
}

/// One usage window returned by a subscription quota endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    pub id: String,
    pub label: String,
    pub used_percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<i64>,
}

/// Last successfully read quota snapshot for an account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountQuota {
    pub fetched_at_ms: i64,
    #[serde(default)]
    pub windows: Vec<QuotaWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits_balance: Option<String>,
}

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("{0}")]
    Message(String),
    #[error("{context}（HTTP {status}）：{message}")]
    Http {
        status: u16,
        context: String,
        message: String,
    },
    #[error("凭据存储失败：{0}")]
    Vault(String),
}

impl AuthError {
    pub fn http_status(&self) -> Option<u16> {
        match self {
            Self::Http { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// A 4xx self-authentication refusal (other than timeout/rate limit)
    /// means the stored sign-in is no longer usable.
    pub fn is_sign_in_revoked(&self) -> bool {
        let Some(status) = self.http_status() else {
            return false;
        };
        (400..500).contains(&status) && !matches!(status, 408 | 429)
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn truncate(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}
