use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Protocol spoken by an inbound endpoint or an upstream provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    #[default]
    OpenAi,
    Responses,
    Anthropic,
    Gemini,
}

impl Protocol {
    /// Builds the chat completions endpoint URL (OpenAI Chat protocol).
    pub fn chat_completions_url(self, base_url: &str) -> String {
        let trimmed = base_url.trim().trim_end_matches('/');
        if trimmed.ends_with("/chat/completions") {
            trimmed.to_string()
        } else {
            format!("{trimmed}/chat/completions")
        }
    }

    /// Builds the upstream endpoint URL for a given protocol, model and stream mode.
    pub fn upstream_url(self, base_url: &str, model: &str, _stream: bool) -> String {
        let trimmed = base_url.trim().trim_end_matches('/');
        match self {
            Self::OpenAi => self.chat_completions_url(trimmed),
            Self::Responses => {
                if trimmed.ends_with("/responses") {
                    trimmed.to_string()
                } else {
                    format!("{trimmed}/responses")
                }
            }
            Self::Anthropic => {
                if trimmed.ends_with("/v1/messages") {
                    trimmed.to_string()
                } else if trimmed.ends_with("/v1") {
                    format!("{trimmed}/messages")
                } else {
                    format!("{trimmed}/v1/messages")
                }
            }
            Self::Gemini => {
                let action = "generateContent";
                // `stream` parameter is passed via URL suffix by caller when needed;
                // here `upstream_url` is non-stream default, see `gemini_url`.
                self.gemini_url(trimmed, model, action)
            }
        }
    }

    /// Gemini-specific URL builder supporting `:streamGenerateContent`.
    pub fn gemini_url(self, base_url: &str, model: &str, action: &str) -> String {
        let trimmed = base_url.trim().trim_end_matches('/');
        let action = action.trim_start_matches(':');
        let clean_model = model.trim_start_matches("models/");

        let prefix = if trimmed.ends_with("/models") {
            trimmed.to_string()
        } else if trimmed.ends_with("/v1beta") || trimmed.ends_with("/v1") {
            format!("{trimmed}/models")
        } else {
            format!("{trimmed}/v1beta/models")
        };

        format!("{prefix}/{clean_model}:{action}")
    }

    /// Builds the upstream URL including Gemini streaming action.
    pub fn generation_url(self, base_url: &str, model: &str, stream: bool) -> String {
        match self {
            Self::Gemini => self.gemini_url(
                base_url,
                model,
                if stream {
                    "streamGenerateContent"
                } else {
                    "generateContent"
                },
            ),
            _ => self.upstream_url(base_url, model, stream),
        }
    }

    /// Authentication and version headers required by this protocol.
    pub fn auth_headers(self, api_key: &str) -> Vec<(String, String)> {
        let key = api_key.trim();
        if key.is_empty() {
            return Vec::new();
        }
        match self {
            Self::OpenAi | Self::Responses => {
                vec![("Authorization".to_string(), format!("Bearer {key}"))]
            }
            Self::Anthropic => vec![
                ("x-api-key".to_string(), key.to_string()),
                ("anthropic-version".to_string(), "2023-06-01".to_string()),
            ],
            Self::Gemini => vec![("x-goog-api-key".to_string(), key.to_string())],
        }
    }

    /// Protocol auth headers with user-defined headers merged on top.
    ///
    /// Custom headers replace protocol headers with the same name
    /// (case-insensitive) while preserving their order otherwise.
    pub fn auth_headers_with(
        self,
        api_key: &str,
        extra: &HashMap<String, String>,
    ) -> Vec<(String, String)> {
        let mut headers = self.auth_headers(api_key);
        for (name, value) in extra {
            let trimmed_name = name.trim();
            if trimmed_name.is_empty() {
                continue;
            }
            headers.retain(|(existing, _)| !existing.eq_ignore_ascii_case(trimmed_name));
            headers.push((trimmed_name.to_string(), value.trim().to_string()));
        }
        headers
    }

    /// Builds the upstream model-list URL for this protocol.
    ///
    /// Accepts either a base URL or a pasted endpoint URL (for example
    /// `.../v1/chat/completions` or `.../v1/messages`) and resolves it to the
    /// matching models endpoint without duplicating path segments.
    pub fn models_url(self, base_url: &str) -> String {
        let trimmed = base_url.trim().trim_end_matches('/');
        match self {
            Self::OpenAi => {
                if let Some(base) = trimmed.strip_suffix("/chat/completions") {
                    format!("{base}/models")
                } else if trimmed.ends_with("/models") {
                    trimmed.to_string()
                } else {
                    format!("{trimmed}/models")
                }
            }
            Self::Responses => {
                if let Some(base) = trimmed.strip_suffix("/responses") {
                    format!("{base}/models")
                } else if trimmed.ends_with("/models") {
                    trimmed.to_string()
                } else {
                    format!("{trimmed}/models")
                }
            }
            Self::Anthropic => {
                if let Some(base) = trimmed.strip_suffix("/v1/messages") {
                    format!("{base}/v1/models")
                } else if let Some(base) = trimmed.strip_suffix("/messages") {
                    format!("{base}/models")
                } else if trimmed.ends_with("/models") {
                    trimmed.to_string()
                } else if trimmed.ends_with("/v1") {
                    format!("{trimmed}/models")
                } else {
                    format!("{trimmed}/v1/models")
                }
            }
            Self::Gemini => {
                if trimmed.ends_with("/models") {
                    trimmed.to_string()
                } else if trimmed.ends_with("/v1beta") || trimmed.ends_with("/v1") {
                    format!("{trimmed}/models")
                } else {
                    format!("{trimmed}/v1beta/models")
                }
            }
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Responses => "responses",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
        }
    }
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Protocol {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "openai" => Ok(Self::OpenAi),
            "responses" => Ok(Self::Responses),
            "anthropic" => Ok(Self::Anthropic),
            "gemini" => Ok(Self::Gemini),
            other => Err(format!("unsupported protocol `{other}`")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serde_uses_lowercase_protocol_names() {
        assert_eq!(
            serde_json::to_string(&Protocol::OpenAi).unwrap(),
            "\"openai\""
        );
        assert_eq!(
            serde_json::from_str::<Protocol>("\"anthropic\"").unwrap(),
            Protocol::Anthropic
        );
        assert!(serde_json::from_str::<Protocol>("\"bogus\"").is_err());
    }

    #[test]
    fn url_builder_handles_all_four_protocols() {
        assert_eq!(
            Protocol::OpenAi.chat_completions_url("https://api.example.com/v1/"),
            "https://api.example.com/v1/chat/completions"
        );
        assert_eq!(
            Protocol::Anthropic.upstream_url("https://api.anthropic.com", "m", false),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            Protocol::Anthropic.upstream_url("https://api.anthropic.com/v1", "m", false),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            Protocol::Gemini.generation_url("https://generativelanguage.googleapis.com", "models/gemini-pro", true),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-pro:streamGenerateContent"
        );
        assert_eq!(
            Protocol::Responses.upstream_url("https://api.openai.com/v1", "gpt-5", true),
            "https://api.openai.com/v1/responses"
        );
    }

    #[test]
    fn models_url_resolves_base_and_pasted_endpoints() {
        assert_eq!(
            Protocol::OpenAi.models_url("https://api.example.com/v1"),
            "https://api.example.com/v1/models"
        );
        assert_eq!(
            Protocol::OpenAi.models_url("https://api.example.com/v1/chat/completions"),
            "https://api.example.com/v1/models"
        );
        assert_eq!(
            Protocol::Responses.models_url("https://api.example.com/v1/responses"),
            "https://api.example.com/v1/models"
        );
        assert_eq!(
            Protocol::Anthropic.models_url("https://api.anthropic.com"),
            "https://api.anthropic.com/v1/models"
        );
        assert_eq!(
            Protocol::Anthropic.models_url("https://api.anthropic.com/v1/messages"),
            "https://api.anthropic.com/v1/models"
        );
        assert_eq!(
            Protocol::Gemini.models_url("https://generativelanguage.googleapis.com"),
            "https://generativelanguage.googleapis.com/v1beta/models"
        );
        assert_eq!(
            Protocol::Gemini.models_url("https://relay.example.com/v1beta"),
            "https://relay.example.com/v1beta/models"
        );
    }

    #[test]
    fn auth_headers_match_vendor_conventions() {
        assert_eq!(
            Protocol::OpenAi.auth_headers("sk-1"),
            vec![("Authorization".into(), "Bearer sk-1".into())]
        );
        assert!(Protocol::Anthropic
            .auth_headers("sk-1")
            .iter()
            .any(|(k, v)| k == "x-api-key" && v == "sk-1"));
        assert!(Protocol::Gemini
            .auth_headers("k")
            .iter()
            .any(|(k2, _)| k2 == "x-goog-api-key"));
        assert!(Protocol::Anthropic.auth_headers("").is_empty());
    }
}
