//! Lightweight session affinity: keep a conversation on the same credential
//! (API key or subscription account) so upstream prompt caches stay warm.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use agentx_core::ir::{ContentBlock, ImageSource, Request, Role};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// How long an idle binding is kept. Refreshed on every successful request.
pub(crate) const BINDING_TTL: Duration = Duration::from_secs(30 * 60);
/// Hard cap on in-memory bindings per gateway process.
const MAX_BINDINGS: usize = 4096;

/// Which credential a conversation is currently stuck to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AffinityTarget {
    ApiKey { fingerprint: String },
    Account { id: String },
}

struct Binding {
    target: AffinityTarget,
    touched: Instant,
}

/// Bounded, in-memory affinity table. No persistence: fresh starts simply
/// fall back to round-robin until the first answer records a binding.
#[derive(Default)]
pub(crate) struct AffinityStore {
    entries: HashMap<String, Binding>,
}

impl AffinityStore {
    pub(crate) fn preferred(&mut self, key: &str) -> Option<AffinityTarget> {
        let expired = self
            .entries
            .get(key)
            .is_some_and(|entry| entry.touched.elapsed() > BINDING_TTL);
        if expired {
            self.entries.remove(key);
            return None;
        }
        self.entries.get(key).map(|entry| entry.target.clone())
    }

    pub(crate) fn remember(&mut self, key: String, target: AffinityTarget) {
        let now = Instant::now();
        if self.entries.len() >= MAX_BINDINGS * 2 {
            self.entries
                .retain(|_, entry| now.duration_since(entry.touched) <= BINDING_TTL);
        }
        self.entries.insert(
            key,
            Binding {
                target,
                touched: now,
            },
        );
        if self.entries.len() > MAX_BINDINGS {
            let cutoff = now.checked_sub(BINDING_TTL);
            if let Some(cutoff) = cutoff {
                self.entries.retain(|_, entry| entry.touched >= cutoff);
            }
            while self.entries.len() > MAX_BINDINGS {
                let Some(oldest) = self
                    .entries
                    .iter()
                    .min_by_key(|(_, entry)| entry.touched)
                    .map(|(key, _)| key.clone())
                else {
                    break;
                };
                self.entries.remove(&oldest);
            }
        }
    }

    pub(crate) fn forget(&mut self, key: &str) {
        self.entries.remove(key);
    }
}

pub(crate) fn sha256_hex(parts: &[&[u8]]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub(crate) fn key_fingerprint(key: &str) -> String {
    sha256_hex(&[key.as_bytes()])
}

pub(crate) fn map_key(provider_id: &str, session_key: &str) -> String {
    format!("{provider_id}\0{session_key}")
}

fn hash_tagged(prefix: &str, value: &str) -> String {
    sha256_hex(&[prefix.as_bytes(), b"\0", value.as_bytes()])
}

fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn explicit_session(protocol: agentx_core::Protocol, body: &Value) -> Option<String> {
    for key in [
        "prompt_cache_key",
        "session_id",
        "conversation_id",
        "thread_id",
    ] {
        if let Some(id) = non_empty_str(body.get(key)) {
            return Some(id.to_string());
        }
    }
    if let Some(conversation) = body.get("conversation") {
        if let Some(id) = non_empty_str(Some(conversation)) {
            return Some(id.to_string());
        }
        if let Some(id) = non_empty_str(conversation.get("id")) {
            return Some(id.to_string());
        }
    }
    if let Some(metadata) = body.get("metadata") {
        for key in ["session_id", "conversation_id", "thread_id"] {
            if let Some(id) = non_empty_str(metadata.get(key)) {
                return Some(id.to_string());
            }
        }
        // Some gateways deduplicate across protocols via metadata.user_id.
        if protocol == agentx_core::Protocol::Gemini {
            if let Some(id) = non_empty_str(metadata.get("user_id")) {
                return Some(id.to_string());
            }
        }
    }
    if let Some(id) = non_empty_str(body.get("previous_response_id")) {
        return Some(id.to_string());
    }
    None
}

/// Fingerprint of the conversation opening (system prompt + first user turn),
/// stable across turns when clients resend the full history without explicit
/// session ids.
fn conversation_fingerprint(req: &Request) -> Option<String> {
    let first_user = req.messages.iter().find(|m| m.role == Role::User)?;
    let mut hasher = Sha256::new();
    for text in &req.system {
        hasher.update(text.as_bytes());
        hasher.update([0x1e]);
    }
    for block in &first_user.blocks {
        match block {
            ContentBlock::Text(text) => {
                hasher.update(b"t");
                hasher.update(text.as_bytes());
            }
            ContentBlock::Image(image) => match &image.source {
                ImageSource::Base64 { media_type, data } => {
                    hasher.update(b"b");
                    hasher.update(media_type.as_bytes());
                    hasher.update(data.as_bytes());
                }
                ImageSource::Url { url, .. } => {
                    hasher.update(b"u");
                    hasher.update(url.as_bytes());
                }
            },
            ContentBlock::ToolResult { content, .. } => {
                hasher.update(b"r");
                hasher.update(content.as_bytes());
            }
            _ => {}
        }
        hasher.update([0x1f]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    Some(out)
}

/// Derives a bounded affinity key for the request, preferring explicit client
/// conversation identifiers and falling back to a conversation fingerprint.
pub(crate) fn session_key(
    protocol: agentx_core::Protocol,
    body: &Value,
    req: &Request,
) -> Option<String> {
    if let Some(id) = explicit_session(protocol, body) {
        return Some(hash_tagged("id", &id));
    }
    conversation_fingerprint(req).map(|fp| hash_tagged("fp", &fp))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn affinity_store_remembers_and_forgets() {
        let mut store = AffinityStore::default();
        assert!(store.preferred("k").is_none());
        store.remember(
            "k".into(),
            AffinityTarget::Account {
                id: "acct-1".into(),
            },
        );
        assert_eq!(
            store.preferred("k"),
            Some(AffinityTarget::Account {
                id: "acct-1".into()
            })
        );
        store.forget("k");
        assert!(store.preferred("k").is_none());
    }

    #[test]
    fn explicit_session_ids_override_fingerprint() {
        let req = Request {
            model: "m".into(),
            system: vec![],
            messages: vec![],
            tools: vec![],
            tool_choice: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            stop: vec![],
            stream: false,
            reasoning: None,
            prompt_cache_key: None,
            prompt_cache_retention: None,
            cache_control_requested: false,
            extra: Default::default(),
        };
        let a = session_key(
            agentx_core::Protocol::Responses,
            &serde_json::json!({ "prompt_cache_key": "sess-1" }),
            &req,
        )
        .unwrap();
        let b = session_key(
            agentx_core::Protocol::Responses,
            &serde_json::json!({ "prompt_cache_key": "sess-1" }),
            &req,
        )
        .unwrap();
        let c = session_key(
            agentx_core::Protocol::Responses,
            &serde_json::json!({ "prompt_cache_key": "sess-2" }),
            &req,
        )
        .unwrap();
        assert_eq!(a, b);
        assert_ne!(a, c);
    }
}
