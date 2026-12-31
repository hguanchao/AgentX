use std::collections::HashMap;

use agentx_core::ClientIdentity;
use axum::http::{header, HeaderMap};

/// 读取调用方请求的 User-Agent（去除首尾空白，空值视为未提供）。
pub(crate) fn request_user_agent(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::USER_AGENT)?
        .to_str()
        .ok()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// 按供应商配置的客户端标识计算并写入 `User-Agent`。
///
/// 优先级：供应商自定义请求头中的 `User-Agent` > 固定客户端标识 /
/// 透传调用方 User-Agent > 调用方或请求库的默认值。
pub(crate) fn apply_client_identity(
    headers: &mut Vec<(String, String)>,
    custom_headers: &HashMap<String, String>,
    identity: ClientIdentity,
    caller_user_agent: Option<&str>,
) {
    if custom_headers
        .keys()
        .any(|name| name.trim().eq_ignore_ascii_case("user-agent"))
    {
        return;
    }
    let user_agent = match identity {
        ClientIdentity::Passthrough => caller_user_agent
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        fixed => fixed.user_agent().map(str::to_string),
    };
    let Some(user_agent) = user_agent else {
        return;
    };
    headers.retain(|(name, _)| !name.trim().eq_ignore_ascii_case("user-agent"));
    headers.push(("User-Agent".to_string(), user_agent));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers_with_ua(value: &str) -> Vec<(String, String)> {
        vec![("User-Agent".to_string(), value.to_string())]
    }

    #[test]
    fn passthrough_forwards_caller_user_agent() {
        let mut headers = headers_with_ua("agentx/0.1.0");
        apply_client_identity(
            &mut headers,
            &HashMap::new(),
            ClientIdentity::Passthrough,
            Some("claude-cli/2.1.0 (external, cli)"),
        );
        assert_eq!(
            headers,
            vec![(
                "User-Agent".to_string(),
                "claude-cli/2.1.0 (external, cli)".to_string()
            )]
        );
    }

    #[test]
    fn passthrough_without_caller_keeps_existing_user_agent() {
        let mut headers = headers_with_ua("claude-cli/2.1.0 (external, cli)");
        apply_client_identity(
            &mut headers,
            &HashMap::new(),
            ClientIdentity::Passthrough,
            None,
        );
        assert_eq!(headers, headers_with_ua("claude-cli/2.1.0 (external, cli)"));
    }

    #[test]
    fn fixed_identity_overrides_existing_user_agent() {
        let mut headers = headers_with_ua("agentx/0.1.0");
        apply_client_identity(
            &mut headers,
            &HashMap::new(),
            ClientIdentity::Codex,
            Some("claude-cli/2.1.0 (external, cli)"),
        );
        assert_eq!(
            headers,
            vec![(
                "User-Agent".to_string(),
                ClientIdentity::Codex.user_agent().unwrap().to_string()
            )]
        );
    }

    #[test]
    fn custom_header_user_agent_wins() {
        let custom = HashMap::from([("user-agent".to_string(), "custom/1.0".to_string())]);
        let mut headers = headers_with_ua("custom/1.0");
        apply_client_identity(&mut headers, &custom, ClientIdentity::ClaudeCode, None);
        assert_eq!(headers, headers_with_ua("custom/1.0"));
    }
}
