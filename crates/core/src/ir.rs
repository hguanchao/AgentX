use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Canonical role of a message in the IR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    Developer,
    User,
    Assistant,
    Tool,
}

/// Source of an image content block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ImageSource {
    Base64 {
        media_type: String,
        data: String,
    },
    Url {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media_type: Option<String>,
    },
}

/// Protocol-agnostic image block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageBlock {
    pub source: ImageSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Anthropic-style prompt cache marker, retained when translating to Anthropic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<Value>,
}

impl ImageBlock {
    /// Parses a base64 `data:image/...;base64,...` URI into an image block.
    pub fn from_data_uri(url: &str, detail: Option<String>) -> Option<Self> {
        let (media_type, data) = parse_data_uri(url)?;
        Some(Self {
            source: ImageSource::Base64 { media_type, data },
            detail,
            cache_control: None,
        })
    }

    /// Builds an image block from a plain URL (or falls back to base64 for data URIs).
    pub fn from_url(url: &str, detail: Option<String>) -> Self {
        if let Some(image) = Self::from_data_uri(url, detail.clone()) {
            return image;
        }
        Self {
            source: ImageSource::Url {
                url: url.to_string(),
                media_type: None,
            },
            detail,
            cache_control: None,
        }
    }

    /// Returns a data URI for base64 images; URLs are returned unchanged.
    pub fn url_string(&self) -> String {
        match &self.source {
            ImageSource::Base64 { media_type, data } => {
                format!("data:{media_type};base64,{data}")
            }
            ImageSource::Url { url, .. } => url.clone(),
        }
    }
}

/// Best-effort image MIME type from a URL path or data URI extension.
pub fn guess_image_media_type(url: &str) -> &'static str {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    if path.ends_with(".png") {
        "image/png"
    } else if path.ends_with(".webp") {
        "image/webp"
    } else if path.ends_with(".gif") {
        "image/gif"
    } else {
        "image/jpeg"
    }
}

/// Parses `data:<mime>;base64,<data>` image URIs.
pub fn parse_data_uri(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    let mut pieces = meta.split(';');
    let mime = pieces.next().unwrap_or_default().trim();
    if !meta.split(';').any(|p| p.eq_ignore_ascii_case("base64")) {
        return None;
    }
    let media_type = if mime.starts_with("image/") {
        mime.to_string()
    } else if mime.is_empty() {
        "image/png".to_string()
    } else {
        return None;
    };
    Some((media_type, data.to_string()))
}

/// Request-side reasoning / thinking parameters normalized across protocols.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReasoningConfig {
    /// Normalized effort level (`minimal`, `low`, `medium`, `high`, `none`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Anthropic / Gemini thinking token budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_tokens: Option<u64>,
    /// Reasoning summary mode (`auto`, `concise`, `detailed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Whether to request visible thought summaries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_thoughts: Option<bool>,
}

impl ReasoningConfig {
    pub fn is_empty(&self) -> bool {
        self.effort.is_none()
            && self.budget_tokens.is_none()
            && self.summary.is_none()
            && self.include_thoughts.is_none()
    }

    /// Effective effort level, deriving an approximate level from an explicit
    /// token budget when a client only provided the latter.
    pub fn effective_effort(&self) -> Option<String> {
        if let Some(effort) = &self.effort {
            let normalized = effort.trim().to_ascii_lowercase();
            if !normalized.is_empty() {
                return Some(normalized);
            }
        }
        self.budget_tokens.map(|budget| {
            if budget == 0 {
                "none".to_string()
            } else if budget <= 1024 {
                "low".to_string()
            } else if budget <= 4096 {
                "medium".to_string()
            } else {
                "high".to_string()
            }
        })
    }

    pub fn effective_budget(&self) -> Option<u64> {
        if let Some(budget) = self.budget_tokens {
            return Some(budget);
        }
        match self.effective_effort().as_deref() {
            Some("none") | Some("off") | Some("disabled") => Some(0),
            Some("minimal") => Some(1024),
            Some("low") => Some(1024),
            Some("medium") => Some(4096),
            Some("high") | Some("xhigh") | Some("max") => Some(8192),
            _ => None,
        }
    }
}

/// One content block inside a message or assistant output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ContentBlock {
    Text(String),
    Image(ImageBlock),
    Thinking {
        text: String,
        signature: Option<String>,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        is_error: bool,
    },
}

/// A conversation turn carrying ordered content blocks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub blocks: Vec<ContentBlock>,
}

/// Tool definition in the IR (`parameters` is a JSON Schema object).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub parameters: Value,
}

/// Tool call emitted by the assistant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
}

/// Protocol-agnostic request IR.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub model: String,
    #[serde(default)]
    pub system: Vec<String>,
    pub messages: Vec<Message>,
    #[serde(default)]
    pub tools: Vec<ToolSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(default)]
    pub stop: Vec<String>,
    #[serde(default)]
    pub stream: bool,
    /// Reasoning / thinking configuration normalized across protocols.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ReasoningConfig>,
    /// OpenAI prompt cache key (also used to stick sessions to a credential).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_cache_key: Option<String>,
    /// OpenAI prompt cache retention policy (`in_memory` / `24h`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_cache_retention: Option<String>,
    /// True when the inbound request explicitly asked for prompt caching
    /// (e.g. Anthropic `cache_control` blocks).
    #[serde(default)]
    pub cache_control_requested: bool,
    /// Unmodeled OpenAI Chat fields forwarded on OpenAI Chat passthrough.
    #[serde(default)]
    pub extra: Map<String, Value>,
}

impl Request {
    pub fn has_tool_calls_only_assistant(&self) -> bool {
        self.messages.iter().any(|m| {
            m.blocks
                .iter()
                .any(|b| matches!(b, ContentBlock::ToolUse { .. }))
        })
    }
}

/// Token usage reported by an upstream or derived from one.
///
/// `prompt_tokens` is the total input token count (including cached tokens);
/// `cache_read_tokens` and `cache_write_tokens` are informational subsets of
/// that input, normalized across providers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    #[serde(default)]
    pub cache_read_tokens: u64,
    #[serde(default)]
    pub cache_write_tokens: u64,
}

impl Usage {
    pub fn new(prompt: u64, completion: u64, total: u64) -> Self {
        Self {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: if total > 0 {
                total
            } else {
                prompt + completion
            },
            cache_read_tokens: 0,
            cache_write_tokens: 0,
        }
    }

    /// Attaches cache token counts (both are subsets of `prompt_tokens`).
    pub fn with_cache(mut self, cache_read: u64, cache_write: u64) -> Self {
        self.cache_read_tokens = cache_read;
        self.cache_write_tokens = cache_write;
        self
    }

    pub fn cache_total(&self) -> u64 {
        self.cache_read_tokens + self.cache_write_tokens
    }

    /// Input tokens excluding cached reads/writes.
    pub fn uncached_prompt_tokens(&self) -> u64 {
        self.prompt_tokens.saturating_sub(self.cache_total())
    }

    /// Extracts OpenAI-shaped `usage` (including cached prompt details) if present.
    pub fn from_value(value: &Value) -> Option<Self> {
        let usage = value.get("usage")?.as_object()?;
        let prompt = usage
            .get("prompt_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let completion = usage
            .get("completion_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let total = usage
            .get("total_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(prompt + completion);
        let details = usage.get("prompt_tokens_details");
        let cache_read = details
            .and_then(|d| d.get("cached_tokens"))
            .and_then(Value::as_u64)
            .or_else(|| usage.get("prompt_cache_hit_tokens").and_then(Value::as_u64))
            .or_else(|| usage.get("cached_tokens").and_then(Value::as_u64))
            .unwrap_or(0);
        let cache_write = details
            .and_then(|d| d.get("cache_creation_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        Some(Self::new(prompt, completion, total).with_cache(cache_read, cache_write))
    }
}

/// Normalized stop reason shared by protocol adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishReason {
    Stop,
    Length,
    ToolCalls,
    ContentFilter,
}

/// Protocol-agnostic non-stream assistant response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: String,
    pub model: String,
    pub text: String,
    #[serde(default)]
    pub thinking: Vec<String>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCall>,
    pub stop_reason: FinishReason,
    pub usage: Usage,
}

/// Kind of a streaming content block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockKind {
    Text,
    Thinking,
    ToolUse { id: String, name: String },
}

/// Unified streaming event produced by stream decoders and consumed by stream encoders.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    MessageStart {
        id: String,
        model: String,
    },
    BlockStart {
        index: usize,
        kind: BlockKind,
    },
    TextDelta {
        index: usize,
        text: String,
    },
    ThinkingDelta {
        index: usize,
        text: String,
    },
    ToolArgsDelta {
        index: usize,
        json: String,
    },
    BlockStop {
        index: usize,
    },
    MessageDelta {
        stop_reason: Option<FinishReason>,
        usage: Option<Usage>,
    },
    MessageStop,
    Error {
        message: String,
    },
}

/// Formats an OpenAI-compatible error body.
pub fn openai_error_body(message: &str, kind: &str, code: &str) -> Value {
    serde_json::json!({
        "error": {
            "message": message,
            "type": kind,
            "code": code,
        }
    })
}

/// Collects model names across providers, preserving first-seen order.
pub fn unique_models(models: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = BTreeMap::new();
    let mut out = Vec::new();
    for m in models {
        if !m.is_empty() && seen.insert(m.clone(), ()).is_none() {
            out.push(m);
        }
    }
    out
}

/// Extracts text from an arbitrary JSON content value (`string` or content array).
pub(crate) fn plain_text_of(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

/// Normalizes common effort spellings to values accepted by OpenAI reasoning APIs.
pub fn normalize_effort(effort: &str) -> Option<String> {
    let normalized = effort.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }
    Some(match normalized.as_str() {
        "minimal" | "low" | "medium" | "high" => normalized,
        "off" | "disabled" => "none".to_string(),
        "max" | "xhigh" | "extra_high" => "high".to_string(),
        "auto" | "adaptive" => "medium".to_string(),
        _ => return Some(normalized),
    })
}

/// Generates a stable-ish tool call id when an upstream omits one.
pub fn fallback_tool_id(seed_index: usize) -> String {
    format!("call_{:016x}", rand_u64().wrapping_add(seed_index as u64))
}

fn rand_u64() -> u64 {
    // Avoid external RNG deps: derive entropy from system clock and address space.
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E3779B97F4A7C15);
    let addr = (&t as *const u64 as usize) as u64;
    t ^ addr.rotate_left(17)
}
