//! 供应商请求使用的客户端标识（User-Agent）策略。

use std::fmt;

use serde::{Deserialize, Serialize};

/// 决定发往上游时携带哪个 `User-Agent`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClientIdentity {
    /// 透传调用方 Agent 的 User-Agent；调用方未提供时沿用 AgentX 默认值。
    #[default]
    Passthrough,
    ClaudeCode,
    Codex,
    GeminiCli,
    OpenCode,
    Pi,
}

impl ClientIdentity {
    /// 返回该客户端标识对应的固定 User-Agent；透传模式返回 `None`。
    pub fn user_agent(self) -> Option<&'static str> {
        match self {
            Self::Passthrough => None,
            Self::ClaudeCode => Some("claude-cli/2.1.0 (external, cli)"),
            Self::Codex => Some("codex_cli_rs/0.160.0 (Windows 11; x64)"),
            Self::GeminiCli => Some("GeminiCLI/0.9.0 (win32; x64)"),
            Self::OpenCode => Some("opencode/1.19.6"),
            Self::Pi => Some("pi/1.8.0"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passthrough => "passthrough",
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::GeminiCli => "gemini-cli",
            Self::OpenCode => "opencode",
            Self::Pi => "pi",
        }
    }
}

impl fmt::Display for ClientIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_passthrough_and_serializes_kebab_case() {
        assert_eq!(ClientIdentity::default(), ClientIdentity::Passthrough);
        assert_eq!(
            serde_json::to_string(&ClientIdentity::GeminiCli).unwrap(),
            "\"gemini-cli\""
        );
        assert_eq!(
            serde_json::from_str::<ClientIdentity>("\"claude-code\"").unwrap(),
            ClientIdentity::ClaudeCode
        );
    }

    #[test]
    fn presets_have_fixed_user_agents() {
        assert_eq!(ClientIdentity::Passthrough.user_agent(), None);
        assert!(ClientIdentity::ClaudeCode
            .user_agent()
            .unwrap()
            .starts_with("claude-cli/"));
        assert!(ClientIdentity::Codex
            .user_agent()
            .unwrap()
            .starts_with("codex_cli_rs/"));
        assert!(ClientIdentity::GeminiCli
            .user_agent()
            .unwrap()
            .starts_with("GeminiCLI/"));
        assert_eq!(
            ClientIdentity::OpenCode.user_agent(),
            Some("opencode/1.19.6")
        );
        assert_eq!(ClientIdentity::Pi.user_agent(), Some("pi/1.8.0"));
    }
}
