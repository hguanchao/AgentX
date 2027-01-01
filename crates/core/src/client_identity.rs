//! 供应商请求使用的客户端标识（User-Agent）策略。

use std::fmt;

use serde::{Deserialize, Serialize};

/// 决定发往上游时携带哪个 `User-Agent`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ClientIdentity {
    /// 透传调用方 Agent 的 User-Agent；调用方未提供时沿用 AgentX 默认值。
    #[default]
    #[serde(rename = "passthrough")]
    Passthrough,
    #[serde(rename = "claude-code")]
    ClaudeCode,
    #[serde(rename = "codex")]
    Codex,
    /// 谷歌 Antigravity 客户端。保留旧版 `gemini-cli` 配置值以兼容已有供应商配置。
    #[serde(rename = "antigravity", alias = "gemini-cli")]
    GoogleAntigravity,
    #[serde(rename = "opencode", alias = "open-code")]
    OpenCode,
    #[serde(rename = "pi")]
    Pi,
    /// ZCode 桌面客户端。
    #[serde(rename = "zcode")]
    ZCode,
}

impl ClientIdentity {
    /// 返回该客户端标识对应的固定 User-Agent；透传模式返回 `None`。
    pub fn user_agent(self) -> Option<&'static str> {
        match self {
            Self::Passthrough => None,
            Self::ClaudeCode => Some("claude-cli/2.1.0 (external, cli)"),
            Self::Codex => Some("codex_cli_rs/0.160.0 (Windows 11; x64)"),
            // Antigravity 2.38.0（Windows amd64）官方客户端实际发送的 User-Agent。
            Self::GoogleAntigravity => Some(
                "antigravity/hub/2.38.0 (aidev_client; os_type=windows; arch=amd64; cl=1035709027)",
            ),
            Self::OpenCode => Some("opencode/1.19.6"),
            Self::Pi => Some("pi/1.8.0"),
            // ZCode 桌面端请求 Z.ai 接口时发送的 User-Agent（与 Magpie 的实现一致）。
            Self::ZCode => Some("ZCode/3.14.3"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passthrough => "passthrough",
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::GoogleAntigravity => "antigravity",
            Self::OpenCode => "opencode",
            Self::Pi => "pi",
            Self::ZCode => "zcode",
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
    fn defaults_to_passthrough_and_round_trips_wire_names() {
        assert_eq!(ClientIdentity::default(), ClientIdentity::Passthrough);
        for identity in [
            ClientIdentity::Passthrough,
            ClientIdentity::ClaudeCode,
            ClientIdentity::Codex,
            ClientIdentity::GoogleAntigravity,
            ClientIdentity::OpenCode,
            ClientIdentity::Pi,
            ClientIdentity::ZCode,
        ] {
            let wire = serde_json::to_string(&identity).unwrap();
            assert_eq!(wire, format!("\"{}\"", identity.as_str()));
            assert_eq!(
                serde_json::from_str::<ClientIdentity>(&wire).unwrap(),
                identity
            );
        }
    }

    #[test]
    fn legacy_gemini_cli_value_maps_to_antigravity() {
        assert_eq!(
            serde_json::from_str::<ClientIdentity>("\"gemini-cli\"").unwrap(),
            ClientIdentity::GoogleAntigravity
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
        assert_eq!(
            ClientIdentity::GoogleAntigravity.user_agent(),
            Some(
                "antigravity/hub/2.38.0 (aidev_client; os_type=windows; arch=amd64; cl=1035709027)"
            )
        );
        assert_eq!(
            ClientIdentity::OpenCode.user_agent(),
            Some("opencode/1.19.6")
        );
        assert_eq!(ClientIdentity::Pi.user_agent(), Some("pi/1.8.0"));
        assert_eq!(ClientIdentity::ZCode.user_agent(), Some("ZCode/3.14.3"));
    }
}
