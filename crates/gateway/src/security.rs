//! Outbound request protection: deterministic masking of secrets and
//! personal data, lightweight code-egress detection, placeholder restore on
//! responses, and a stateless preview for the settings UI.
//!
//! Original values live in memory only. Placeholders are stable per value
//! (keyed hash), so prompt caches stay warm and later turns restore cleanly.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use agentx_config::{SecurityAction, SecurityConfig};
use agentx_usage::{SecurityHitRecord, SecurityRecord};
use regex::{Regex, RegexBuilder};
use serde_json::Value;
use sha2::{Digest, Sha256};

const MAX_PENDING_PLACEHOLDER: usize = 48;
const CODE_GIT_MIN_BYTES: usize = 128 * 1024;

pub struct SecurityEngine {
    key: [u8; 32],
    values: Mutex<HashMap<String, String>>,
}

#[derive(Debug)]
pub enum GuardOutcome {
    Allow(Option<SecurityRecord>),
    Block {
        record: SecurityRecord,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Category {
    Secrets,
    Personal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Validator {
    None,
    Email,
    Phone,
    IdCard,
    BankCard,
}

struct BuiltinRule {
    kind: &'static str,
    category: Category,
    regex: Regex,
    group: usize,
    validator: Validator,
}

/// Cap the placeholder -> original value map so long-running processes with
/// security masking enabled do not grow memory without bound.
const MAX_PLACEHOLDER_VALUES: usize = 8192;

fn placeholder_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{\{[A-Z][A-Z0-9_]{1,24}_[0-9a-f]{8}\}\}").unwrap())
}

fn builtin_rules() -> &'static Vec<BuiltinRule> {
    static RULES: OnceLock<Vec<BuiltinRule>> = OnceLock::new();
    RULES.get_or_init(|| {
        let mut out = Vec::new();
        let mut add = |kind: &'static str,
                       category: Category,
                       pattern: &str,
                       group: usize,
                       validator: Validator| {
            if let Ok(regex) = Regex::new(pattern) {
                out.push(BuiltinRule {
                    kind,
                    category,
                    regex,
                    group,
                    validator,
                });
            }
        };
        add(
            "PRIVATE_KEY",
            Category::Secrets,
            r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
            0,
            Validator::None,
        );
        add(
            "JWT",
            Category::Secrets,
            r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b",
            0,
            Validator::None,
        );
        add(
            "API_KEY",
            Category::Secrets,
            r"\b(?:sk-(?:proj-|ant-|live-|test-)?[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|glpat-[A-Za-z0-9_-]{16,}|AIza[0-9A-Za-z_-]{30,}|xox[baprs]-[A-Za-z0-9-]{10,}|sk_live_[A-Za-z0-9]{16,}|rk_live_[A-Za-z0-9]{16,}|AKIA[0-9A-Z]{16}|ASIA[0-9A-Z]{16}|hf_[A-Za-z0-9]{20,}|gsk_[A-Za-z0-9]{20,}|xai-[A-Za-z0-9]{20,}|npm_[A-Za-z0-9]{20,}|pypi-[A-Za-z0-9_-]{20,}|dop_v1_[a-f0-9]{64}|SG\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}|(?:cfut_|cfat_|cfk_|cfoat_)[A-Za-z0-9_-]{20,})\b",
            0,
            Validator::None,
        );
        add(
            "PASSWORD",
            Category::Secrets,
            r"://[^/\s:@]+:([^@\s/]+)@",
            1,
            Validator::None,
        );
        add(
            "SECRET",
            Category::Secrets,
            r#"(?i)\b(?:password|passwd|pwd|secret|client_secret|api_key|apikey|access_key|access_token|refresh_token|auth_token|private_key|credential)\b\s*[:=]\s*["']?([^\s"'`,;]{6,})"#,
            1,
            Validator::None,
        );
        add(
            "PASSWORD",
            Category::Secrets,
            r#"(?:密码|密钥|令牌|口令)\s*(?:[:=：]|是|为)\s*["']?([^\s"'`,;，。]{6,})"#,
            1,
            Validator::None,
        );
        add(
            "EMAIL",
            Category::Personal,
            r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+\b",
            0,
            Validator::Email,
        );
        add(
            "PHONE",
            Category::Personal,
            r"\b1[3-9]\d{9}\b",
            0,
            Validator::Phone,
        );
        add(
            "ID_CARD",
            Category::Personal,
            r"\b[1-9]\d{5}(?:19|20)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\d{3}[0-9Xx]\b",
            0,
            Validator::IdCard,
        );
        add(
            "BANK_CARD",
            Category::Personal,
            r"\b\d{16,19}\b",
            0,
            Validator::BankCard,
        );
        out
    })
}

impl SecurityEngine {
    /// Loads the local placeholder key, creating it on first use. The key is
    /// only used for deterministic placeholders; original values never
    /// touch the disk.
    pub fn load(config_dir: &Path) -> Self {
        let path = config_dir.join("security.key");
        let key = fs::read_to_string(&path)
            .ok()
            .and_then(|s| decode_key(s.trim()))
            .unwrap_or_else(|| {
                let seed = format!(
                    "{}{}",
                    uuid::Uuid::new_v4().simple(),
                    uuid::Uuid::new_v4().simple()
                );
                let mut hasher = Sha256::new();
                hasher.update(seed.as_bytes());
                let digest = hasher.finalize();
                let mut key = [0u8; 32];
                key.copy_from_slice(&digest);
                if let Some(parent) = path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
                let _ = fs::write(&path, hex);
                key
            });
        Self {
            key,
            values: Mutex::new(HashMap::new()),
        }
    }

    #[cfg(test)]
    fn ephemeral() -> Self {
        let mut key = [0u8; 32];
        key[0] = 7;
        key[31] = 9;
        Self {
            key,
            values: Mutex::new(HashMap::new()),
        }
    }

    fn placeholder_for(&self, kind: &str, value: &str) -> String {
        let kind = normalize_kind(kind);
        let mut hasher = Sha256::new();
        hasher.update(self.key);
        hasher.update(b"\0");
        hasher.update(kind.as_bytes());
        hasher.update(b"\0");
        hasher.update(value.as_bytes());
        let digest = hasher.finalize();
        let hash = format!(
            "{:02x}{:02x}{:02x}{:02x}",
            digest[0], digest[1], digest[2], digest[3]
        );
        let placeholder = format!("{{{{{kind}_{hash}}}}}");
        let mut values = self.values.lock().unwrap();
        if values.len() >= MAX_PLACEHOLDER_VALUES && !values.contains_key(&placeholder) {
            // Drop stale mappings rather than growing forever; active requests
            // are bounded by this window as well.
            values.clear();
        }
        values.insert(placeholder.clone(), value.to_string());
        placeholder
    }

    fn lookup(&self, placeholder: &str) -> Option<String> {
        self.values.lock().unwrap().get(placeholder).cloned()
    }

    /// Replaces every known placeholder in `text` with its original value.
    pub fn restore_text(&self, text: &str) -> String {
        if !text.contains("{{") {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for mat in placeholder_re().find_iter(text) {
            out.push_str(&text[last..mat.start()]);
            match self.lookup(mat.as_str()) {
                Some(original) => out.push_str(&original),
                None => out.push_str(mat.as_str()),
            }
            last = mat.end();
        }
        out.push_str(&text[last..]);
        out
    }

    pub fn restore_json_value(&self, value: &mut Value) -> bool {
        match value {
            Value::String(s) => {
                if !s.contains("{{") {
                    return false;
                }
                let next = self.restore_text(s);
                if next != *s {
                    *s = next;
                    true
                } else {
                    false
                }
            }
            Value::Array(items) => {
                let mut changed = false;
                for item in items {
                    changed |= self.restore_json_value(item);
                }
                changed
            }
            Value::Object(map) => {
                let mut changed = false;
                for item in map.values_mut() {
                    changed |= self.restore_json_value(item);
                }
                changed
            }
            _ => false,
        }
    }

    pub fn restore_json_bytes(&self, bytes: &[u8]) -> Vec<u8> {
        if !bytes.windows(2).any(|w| w == b"{{") {
            return bytes.to_vec();
        }
        let Ok(mut value) = serde_json::from_slice::<Value>(bytes) else {
            return bytes.to_vec();
        };
        if !self.restore_json_value(&mut value) {
            return bytes.to_vec();
        }
        serde_json::to_vec(&value).unwrap_or_else(|_| bytes.to_vec())
    }

    /// Runs the full outbound guard against a JSON request body. The body is
    /// rewritten in place for masked findings.
    pub fn inspect_request(
        &self,
        config: &SecurityConfig,
        provider_id: &str,
        body: &mut Value,
        wire_bytes: usize,
    ) -> GuardOutcome {
        if !config.enabled || skip_provider(config, provider_id) {
            return GuardOutcome::Allow(None);
        }
        if let Err(error) = validate_security_config(config) {
            let mut audit = AuditState::default();
            audit.add("CONFIG", SecurityAction::Block, 1);
            return GuardOutcome::Block {
                record: audit.record(),
                message: format!("安全防护失败：{error}，请求未发送"),
            };
        }
        let compiled = compile_custom_rules(config);
        let mut audit = AuditState::default();
        walk_request(self, config, &compiled, &mut audit, body, None);
        if config.protect_code {
            let metrics = code_metrics(body, wire_bytes);
            if let Some(reason) = metrics.triggered(config) {
                let action = effective_code_action(config.code_action);
                audit.add("CODE_EGRESS", action, 1);
                if action == SecurityAction::Block && audit.blocked.is_none() {
                    audit.blocked = Some(format!("CODE_EGRESS（{reason}）"));
                }
            }
        }
        if let Some(kind) = audit.blocked.clone() {
            return GuardOutcome::Block {
                record: audit.record(),
                message: format!("安全防护拦截请求：命中 {kind}，请求未发送"),
            };
        }
        GuardOutcome::Allow(audit.record_opt())
    }

    /// Stateless preview for the settings UI; does not touch the live map.
    pub fn preview(&self, config: &SecurityConfig, text: &str) -> (String, SecurityRecord) {
        let scratch = SecurityEngine {
            key: self.key,
            values: Mutex::new(HashMap::new()),
        };
        let mut audit = AuditState::default();
        let compiled = compile_custom_rules(config);
        let out = inspect_text(&scratch, config, &compiled, &mut audit, text, None);
        (out, audit.record())
    }

    pub fn stream_restorer(self: &Arc<Self>) -> StreamRestorer {
        StreamRestorer {
            engine: Arc::clone(self),
            pending: HashMap::new(),
        }
    }
}

fn decode_key(raw: &str) -> Option<[u8; 32]> {
    if raw.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (index, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(raw.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

fn normalize_kind(kind: &str) -> String {
    let mut out = String::new();
    for ch in kind.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_matches('_').to_string();
    let base = if out.is_empty() {
        "SECRET".to_string()
    } else if out.len() < 2 || !out.as_bytes()[0].is_ascii_uppercase() {
        // Placeholder tokens must start with a letter and contain at least two
        // kind characters so placeholder_re can recognize and restore them.
        format!("K_{out}")
    } else {
        out
    };
    if base.len() > 24 {
        base[..24].to_string()
    } else {
        base
    }
}

fn skip_provider(config: &SecurityConfig, provider_id: &str) -> bool {
    config.skipped_providers.iter().any(|item| {
        let item = item.trim();
        !item.is_empty()
            && (provider_id == item || provider_id.starts_with(&format!("plugin-{item}-")))
    })
}

fn effective_code_action(action: SecurityAction) -> SecurityAction {
    match action {
        SecurityAction::Block => SecurityAction::Block,
        _ => SecurityAction::Warn,
    }
}

fn action_name(action: SecurityAction) -> &'static str {
    match action {
        SecurityAction::Mask => "mask",
        SecurityAction::Warn => "warn",
        SecurityAction::Block => "block",
    }
}

#[derive(Default)]
struct AuditState {
    record: SecurityRecord,
    blocked: Option<String>,
}

impl AuditState {
    fn add(&mut self, kind: &str, action: SecurityAction, count: u32) {
        if count == 0 {
            return;
        }
        match action {
            SecurityAction::Mask => self.record.masked = self.record.masked.saturating_add(count),
            SecurityAction::Warn => self.record.warned = self.record.warned.saturating_add(count),
            SecurityAction::Block => {
                self.record.blocked = self.record.blocked.saturating_add(count)
            }
        }
        let action = action_name(action);
        if let Some(existing) = self
            .record
            .hits
            .iter_mut()
            .find(|hit| hit.kind == kind && hit.action == action)
        {
            existing.count = existing.count.saturating_add(count);
        } else {
            self.record.hits.push(SecurityHitRecord {
                kind: kind.to_string(),
                action: action.to_string(),
                count,
            });
        }
    }

    fn record_opt(mut self) -> Option<SecurityRecord> {
        if self.record.hits.is_empty() {
            return None;
        }
        self.record
            .hits
            .sort_by(|a, b| a.kind.cmp(&b.kind).then(a.action.cmp(&b.action)));
        Some(self.record)
    }

    fn record(self) -> SecurityRecord {
        let mut record = self.record;
        record
            .hits
            .sort_by(|a, b| a.kind.cmp(&b.kind).then(a.action.cmp(&b.action)));
        record
    }
}

fn is_skipped_field(key: &str) -> bool {
    matches!(
        key,
        "model"
            | "id"
            | "request_id"
            | "response_id"
            | "message_id"
            | "call_id"
            | "tool_call_id"
            | "tool_use_id"
            | "previous_response_id"
            | "encrypted_content"
            | "signature"
            | "thinking"
            | "redacted_thinking"
    )
}

fn is_secret_field(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect();
    matches!(
        normalized.as_str(),
        "password"
            | "passwd"
            | "pwd"
            | "secret"
            | "clientsecret"
            | "token"
            | "accesstoken"
            | "refreshtoken"
            | "authtoken"
            | "apikey"
            | "accesskey"
            | "secretkey"
            | "privatekey"
            | "credential"
            | "credentials"
            | "authorization"
            | "proxyauthorization"
            | "cookie"
            | "setcookie"
    ) || normalized.ends_with("password")
        || normalized.ends_with("passwd")
        || normalized.ends_with("secret")
        || normalized.ends_with("token")
        || normalized.ends_with("apikey")
        || normalized.ends_with("accesskey")
        || normalized.ends_with("secretkey")
        || normalized.ends_with("privatekey")
        || normalized.ends_with("credential")
        || normalized.ends_with("credentials")
}

fn looks_like_variable(value: &str) -> bool {
    let v = value.trim();
    if v.is_empty()
        || matches!(
            v,
            "****" | "***" | "redacted" | "null" | "undefined" | "true" | "false"
        )
        || v.starts_with("{{")
        || v.starts_with("${")
        || (v.starts_with('<') && v.ends_with('>'))
        || v.starts_with('$')
        || v.ends_with('(')
        || v.contains("::")
    {
        return true;
    }
    if v.contains("${") || v.contains("{{") || v.contains("}}") {
        return true;
    }
    false
}

fn allowlisted(allow: &[String], value: &str) -> bool {
    allow
        .iter()
        .any(|item| item.trim().eq_ignore_ascii_case(value.trim()))
}

struct CompiledSecurityRule {
    kind: String,
    prefix: Option<String>,
    regex: Option<Regex>,
}

struct CompiledCustomRules {
    words: Vec<Regex>,
    rules: Vec<CompiledSecurityRule>,
}

/// Compiles custom words and regex rules once per request instead of once per
/// string value in the request body.
fn compile_custom_rules(config: &SecurityConfig) -> CompiledCustomRules {
    let words = config
        .custom_words
        .iter()
        .filter_map(|raw| {
            let word = raw.trim();
            if word.is_empty() {
                return None;
            }
            let pattern = if config.words_whole {
                format!(r"\b{}\b", regex::escape(word))
            } else {
                regex::escape(word)
            };
            RegexBuilder::new(&pattern)
                .case_insensitive(config.words_any_case)
                .build()
                .ok()
        })
        .collect();
    let rules = config
        .custom_rules
        .iter()
        .filter_map(|rule| {
            let kind = if rule.kind.trim().is_empty() {
                "CUSTOM_RULE".to_string()
            } else {
                rule.kind.trim().to_string()
            };
            let prefix = rule.prefix.trim();
            if !prefix.is_empty() {
                return Some(CompiledSecurityRule {
                    kind,
                    prefix: Some(prefix.to_string()),
                    regex: None,
                });
            }
            let regex_text = rule.regex.trim();
            if regex_text.is_empty() {
                return None;
            }
            Regex::new(regex_text)
                .ok()
                .map(|regex| CompiledSecurityRule {
                    kind,
                    prefix: None,
                    regex: Some(regex),
                })
        })
        .collect();
    CompiledCustomRules { words, rules }
}

fn walk_request(
    engine: &SecurityEngine,
    config: &SecurityConfig,
    compiled: &CompiledCustomRules,
    audit: &mut AuditState,
    value: &mut Value,
    parent_key: Option<&str>,
) {
    match value {
        Value::String(text) => {
            let next = inspect_string(engine, config, compiled, audit, text, parent_key);
            if next != *text {
                *text = next;
            }
        }
        Value::Array(items) => {
            for item in items {
                walk_request(engine, config, compiled, audit, item, None);
            }
        }
        Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                if is_skipped_field(key) {
                    continue;
                }
                if is_secret_field(key) {
                    if let Value::String(text) = item {
                        let trimmed = text.trim();
                        if !looks_like_variable(trimmed) && !allowlisted(&config.allowlist, trimmed)
                        {
                            let action = config.secrets_action;
                            audit.add("SECRET", action, 1);
                            if action == SecurityAction::Block && audit.blocked.is_none() {
                                audit.blocked = Some("SECRET".into());
                            } else if action == SecurityAction::Mask {
                                *text = engine.placeholder_for("SECRET", trimmed);
                            }
                            continue;
                        }
                    }
                }
                walk_request(engine, config, compiled, audit, item, Some(key));
            }
        }
        _ => {}
    }
}

fn inspect_string(
    engine: &SecurityEngine,
    config: &SecurityConfig,
    compiled: &CompiledCustomRules,
    audit: &mut AuditState,
    text: &str,
    parent_key: Option<&str>,
) -> String {
    if text.is_empty() || allowlisted(&config.allowlist, text) {
        return text.to_string();
    }
    if let Some(key) = parent_key {
        if is_secret_field(key) {
            let trimmed = text.trim();
            if !looks_like_variable(trimmed) {
                let action = config.secrets_action;
                audit.add("SECRET", action, 1);
                if action == SecurityAction::Block && audit.blocked.is_none() {
                    audit.blocked = Some("SECRET".into());
                }
                if action == SecurityAction::Mask {
                    return engine.placeholder_for("SECRET", trimmed);
                }
                return text.to_string();
            }
        }
    }
    inspect_text(engine, config, compiled, audit, text, parent_key)
}

#[derive(Clone)]
struct Finding {
    start: usize,
    end: usize,
    kind: String,
    category: Category,
}

fn inspect_text(
    engine: &SecurityEngine,
    config: &SecurityConfig,
    compiled: &CompiledCustomRules,
    audit: &mut AuditState,
    text: &str,
    _parent_key: Option<&str>,
) -> String {
    if text.is_empty() || allowlisted(&config.allowlist, text) {
        return text.to_string();
    }
    let mut findings: Vec<Finding> = Vec::new();
    let placeholder_spans: Vec<(usize, usize)> = placeholder_re()
        .find_iter(text)
        .map(|m| (m.start(), m.end()))
        .collect();

    if config.protect_secrets {
        for rule in builtin_rules() {
            if rule.category != Category::Secrets {
                continue;
            }
            for caps in rule.regex.captures_iter(text) {
                if let Some(m) = caps.get(rule.group) {
                    let value = m.as_str();
                    if value.len() < 4 || looks_like_variable(value) {
                        continue;
                    }
                    if let Some((start, end)) = span(caps.get(rule.group), text) {
                        if !overlaps(&placeholder_spans, start, end) {
                            findings.push(Finding {
                                start,
                                end,
                                kind: rule.kind.to_string(),
                                category: Category::Secrets,
                            });
                        }
                    }
                }
            }
        }
        for re in &compiled.words {
            for m in re.find_iter(text) {
                if !overlaps(&placeholder_spans, m.start(), m.end()) {
                    findings.push(Finding {
                        start: m.start(),
                        end: m.end(),
                        kind: "CUSTOM_WORD".to_string(),
                        category: Category::Secrets,
                    });
                }
            }
        }
        for rule in &compiled.rules {
            if let Some(prefix) = &rule.prefix {
                for (start, _) in text.match_indices(prefix.as_str()) {
                    let mut end = start + prefix.len();
                    for ch in text[end..].chars() {
                        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.') {
                            end += ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                    if !overlaps(&placeholder_spans, start, end) {
                        findings.push(Finding {
                            start,
                            end,
                            kind: rule.kind.clone(),
                            category: Category::Secrets,
                        });
                    }
                }
            } else if let Some(re) = &rule.regex {
                for m in re.find_iter(text) {
                    if !overlaps(&placeholder_spans, m.start(), m.end()) {
                        findings.push(Finding {
                            start: m.start(),
                            end: m.end(),
                            kind: rule.kind.clone(),
                            category: Category::Secrets,
                        });
                    }
                }
            }
        }
    }

    if config.protect_personal {
        for rule in builtin_rules() {
            if rule.category != Category::Personal {
                continue;
            }
            for caps in rule.regex.captures_iter(text) {
                let Some(m) = caps.get(rule.group) else {
                    continue;
                };
                let value = m.as_str();
                let valid = match rule.validator {
                    Validator::None => true,
                    Validator::Email => valid_email(value),
                    Validator::Phone => valid_phone(text, m.start(), m.end()),
                    Validator::IdCard => valid_id_card(value),
                    Validator::BankCard => valid_luhn(value),
                };
                if !valid {
                    continue;
                }
                findings.push(Finding {
                    start: m.start(),
                    end: m.end(),
                    kind: rule.kind.to_string(),
                    category: Category::Personal,
                });
            }
        }
    }

    if findings.is_empty() {
        return text.to_string();
    }
    findings.sort_by_key(|f| (f.start, std::cmp::Reverse(f.end)));
    let mut non_overlap: Vec<Finding> = Vec::new();
    let mut last_end = 0usize;
    for finding in findings {
        if finding.start < last_end {
            continue;
        }
        // Avoid counting a bank-card-shaped span that is actually part of valid ID card.
        if finding.kind == "BANK_CARD"
            && non_overlap
                .iter()
                .any(|f| f.kind == "ID_CARD" && f.start <= finding.start && f.end >= finding.end)
        {
            continue;
        }
        last_end = finding.end;
        non_overlap.push(finding);
    }

    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for finding in non_overlap {
        let raw = &text[finding.start..finding.end];
        if raw.is_empty() || allowlisted(&config.allowlist, raw) {
            continue;
        }
        let action = match finding.category {
            Category::Secrets => config.secrets_action,
            Category::Personal => config.personal_action,
        };
        audit.add(&finding.kind, action, 1);
        out.push_str(&text[cursor..finding.start]);
        match action {
            SecurityAction::Mask => {
                out.push_str(&engine.placeholder_for(&finding.kind, raw));
            }
            SecurityAction::Warn => {
                out.push_str(raw);
            }
            SecurityAction::Block => {
                if audit.blocked.is_none() {
                    audit.blocked = Some(finding.kind.clone());
                }
                out.push_str(raw);
            }
        }
        cursor = finding.end;
    }
    out.push_str(&text[cursor..]);
    out
}

fn span(m: Option<regex::Match<'_>>, _text: &str) -> Option<(usize, usize)> {
    m.map(|m| (m.start(), m.end()))
}

fn overlaps(spans: &[(usize, usize)], start: usize, end: usize) -> bool {
    spans.iter().any(|(s, e)| start < *e && end > *s)
}

fn valid_email(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let Some((local, domain)) = lower.split_once('@') else {
        return false;
    };
    if matches!(domain, "example.com" | "example.org" | "example.net")
        || domain.ends_with(".example")
        || domain.ends_with(".test")
        || domain.ends_with(".invalid")
        || matches!(domain, "example.invalid")
    {
        return false;
    }
    if local == "git" && domain == "github.com" {
        return false;
    }
    true
}

fn valid_phone(text: &str, start: usize, end: usize) -> bool {
    let before = &text[..start];
    let after = &text[end..];
    let before_trim = before.trim_end();
    let after_trim = after.trim_start();
    let before_lower = before_trim.to_ascii_lowercase();
    let tail: String = before_lower
        .chars()
        .rev()
        .take(28)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let head: String = after_trim.chars().take(16).collect();
    if tail.ends_with('$')
        || tail.ends_with('¥')
        || tail.ends_with('/')
        || tail.contains("订单号")
        || tail.contains("order_id")
        || tail.contains("orderid")
        || tail.contains("trace")
        || tail.ends_with(" req")
        || tail.ends_with("req=")
        || tail.contains("amount")
        || tail.contains("price")
        || tail.contains("/users/")
        || tail.contains("/user/")
    {
        return false;
    }
    if head.starts_with(" bytes")
        || head.starts_with(" byte")
        || head.starts_with('条')
        || head.starts_with('元')
        || head.starts_with("个")
    {
        return false;
    }
    true
}

fn valid_id_card(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 18 {
        return false;
    }
    let weights = [7u32, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2];
    let map = *b"10X98765432";
    let mut sum = 0u32;
    for (i, weight) in weights.iter().enumerate() {
        let Some(digit) = (bytes[i] as char).to_digit(10) else {
            return false;
        };
        sum += digit * weight;
    }
    let expected = map[(sum % 11) as usize] as char;
    let last = (bytes[17] as char).to_ascii_uppercase();
    last == expected
}

fn valid_luhn(value: &str) -> bool {
    if !(13..=19).contains(&value.len()) || !value.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let mut sum = 0u32;
    let mut double = false;
    for ch in value.chars().rev() {
        let mut n = ch.to_digit(10).unwrap_or(0);
        if double {
            n *= 2;
            if n > 9 {
                n -= 9;
            }
        }
        sum += n;
        double = !double;
    }
    sum > 0 && sum % 10 == 0
}

struct CodeMetrics {
    bytes: usize,
    files: u32,
    git: bool,
}

impl CodeMetrics {
    fn triggered(&self, config: &SecurityConfig) -> Option<String> {
        let max_bytes = config.code_max_bytes.max(64 * 1024) as usize;
        let max_files = config.code_max_files.max(1);
        if self.files >= max_files {
            return Some(format!("{} 个文件", self.files));
        }
        if self.bytes >= max_bytes {
            return Some(format!("{} KB", self.bytes / 1024));
        }
        if self.git && self.bytes >= CODE_GIT_MIN_BYTES {
            return Some(format!("含 Git 历史，{} KB", self.bytes / 1024));
        }
        None
    }
}

fn code_metrics(body: &Value, wire_bytes: usize) -> CodeMetrics {
    static DIFF_RE: OnceLock<Regex> = OnceLock::new();
    static PATH_RE: OnceLock<Regex> = OnceLock::new();
    let diff_re = DIFF_RE.get_or_init(|| {
        Regex::new(r"diff --git a/([^\s\\]+) b/([^\s\\]+)").expect("valid diff regex")
    });
    let path_re = PATH_RE.get_or_init(|| {
        Regex::new(r##""(?:file_path|filePath|path)"\s*:\s*"([^"]+)""##).expect("valid path regex")
    });
    let serialized = serde_json::to_string(body).unwrap_or_default();
    let mut files = HashSet::new();
    for caps in diff_re.captures_iter(&serialized) {
        if let Some(m) = caps.get(2) {
            files.insert(m.as_str().to_string());
        }
    }
    let mut diff_count = 0u32;
    for m in diff_re.find_iter(&serialized) {
        let _ = m;
        diff_count = diff_count.saturating_add(1);
    }
    for caps in path_re.captures_iter(&serialized) {
        if let Some(m) = caps.get(1) {
            let value = m.as_str().trim();
            if !value.is_empty() && value.len() <= 4096 {
                files.insert(value.to_string());
            }
        }
    }
    let file_count = (files.len() as u32).max(diff_count);
    CodeMetrics {
        bytes: wire_bytes.max(serialized.len()),
        files: file_count,
        git: serialized.contains("diff --git ") || serialized.contains(".git/"),
    }
}

/// Stateful placeholder restorer for streaming responses.
pub struct StreamRestorer {
    engine: Arc<SecurityEngine>,
    pending: HashMap<String, String>,
}

impl StreamRestorer {
    /// Feeds one text delta of `channel` and returns the restored prefix that
    /// is safe to emit now. A trailing partial placeholder stays buffered.
    pub fn feed(&mut self, channel: &str, chunk: &str) -> String {
        if chunk.is_empty() {
            return String::new();
        }
        let mut buffer = self.pending.remove(channel).unwrap_or_default();
        buffer.push_str(chunk);
        let mut out = String::new();
        let mut i = 0usize;
        while i < buffer.len() {
            let Some(pos) = buffer[i..].find("{{") else {
                let tail = &buffer[i..];
                // A chunk can end right after the first `{` of a `{{KIND_hash}}`
                // placeholder; hold it until the next chunk reveals the pair.
                if tail.ends_with('{') {
                    out.push_str(&tail[..tail.len() - 1]);
                    self.pending
                        .insert(channel.to_string(), "{".to_string());
                } else {
                    out.push_str(tail);
                }
                break;
            };
            out.push_str(&buffer[i..i + pos]);
            i += pos;
            let candidate = &buffer[i..];
            if let Some(end_rel) = candidate.find("}}") {
                let end = i + end_rel + 2;
                let token = &buffer[i..end];
                if placeholder_re().is_match(token) {
                    match self.engine.lookup(token) {
                        Some(original) => out.push_str(&original),
                        None => out.push_str(token),
                    }
                    i = end;
                    continue;
                }
                out.push_str("{{");
                i += 2;
                continue;
            }
            let can_hold = candidate.len() < MAX_PENDING_PLACEHOLDER
                && candidate
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '{' | '}' | '_'));
            if can_hold {
                self.pending
                    .insert(channel.to_string(), candidate.to_string());
                break;
            }
            out.push_str("{{");
            i += 2;
        }
        out
    }

    /// Whether a channel still holds a split placeholder that needs more input.
    fn has_pending(&self, channel: &str) -> bool {
        self.pending.contains_key(channel)
    }

    /// Restores placeholders in a JSON stream event, keeping a separate
    /// carry buffer per text/tool channel.
    pub fn restore_json_value(&mut self, value: &mut Value, prefix: &str) -> bool {
        restore_stream_json(self, value, prefix)
    }

    pub fn restore_ir_event(&mut self, event: &mut agentx_core::ir::StreamEvent) -> bool {
        use agentx_core::ir::StreamEvent;
        match event {
            StreamEvent::TextDelta { index, text } => {
                let channel = format!("text:{index}");
                if !text.contains("{{") && !self.has_pending(&channel) {
                    return false;
                }
                let next = self.feed(&channel, text);
                if next != *text {
                    *text = next;
                    true
                } else {
                    false
                }
            }
            StreamEvent::ToolArgsDelta { index, json } => {
                let channel = format!("tool:{index}");
                if !json.contains("{{") && !self.has_pending(&channel) {
                    return false;
                }
                let next = self.feed(&channel, json);
                if next != *json {
                    *json = next;
                    true
                } else {
                    false
                }
            }
            StreamEvent::Error { message } => {
                if !message.contains("{{") {
                    return false;
                }
                let next = self.engine.restore_text(message);
                if next != *message {
                    *message = next;
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}

fn restore_stream_json(restorer: &mut StreamRestorer, value: &mut Value, prefix: &str) -> bool {
    match value {
        Value::String(text) => {
            if !text.contains("{{") && !restorer.has_pending(prefix) {
                return false;
            }
            let next = restorer.feed(prefix, text);
            if next != *text {
                *text = next;
                true
            } else {
                false
            }
        }
        Value::Array(items) => {
            let mut changed = false;
            for (i, item) in items.iter_mut().enumerate() {
                changed |= restore_stream_json(restorer, item, &format!("{prefix}[{i}]"));
            }
            changed
        }
        Value::Object(map) => {
            let mut scope = prefix.to_string();
            for key in ["index", "output_index", "content_index", "item_id"] {
                if let Some(v) = map.get(key) {
                    let id = match v {
                        Value::String(s) => s.clone(),
                        Value::Number(n) => n.to_string(),
                        _ => continue,
                    };
                    scope.push_str(&format!("#{key}={id}"));
                }
            }
            let mut changed = false;
            let keys: Vec<String> = map.keys().cloned().collect();
            for key in keys {
                if matches!(
                    key.as_str(),
                    "type"
                        | "id"
                        | "model"
                        | "object"
                        | "role"
                        | "event"
                        | "status"
                        | "stop_reason"
                        | "finish_reason"
                        | "item_id"
                ) {
                    continue;
                }
                if let Some(item) = map.get_mut(&key) {
                    changed |= restore_stream_json(restorer, item, &format!("{scope}.{key}"));
                }
            }
            changed
        }
        _ => false,
    }
}

/// Validates and compiles the user's custom regex rules.
pub fn validate_security_config(config: &SecurityConfig) -> Result<(), String> {
    if config.code_max_files == 0 || config.code_max_files > 100_000 {
        return Err("代码文件数阈值需为 1–100000".into());
    }
    if config.code_max_bytes < 64 * 1024 || config.code_max_bytes > 512 * 1024 * 1024 {
        return Err("请求体积阈值需为 64KB–512MB".into());
    }
    if config.custom_words.len() > 200
        || config
            .custom_words
            .iter()
            .any(|word| word.chars().count() > 256)
    {
        return Err("自定义脱敏词最多 200 条，每条不超过 256 字".into());
    }
    if config.custom_rules.len() > 100 {
        return Err("自定义脱敏规则最多 100 条".into());
    }
    for (index, rule) in config.custom_rules.iter().enumerate() {
        let kind = rule.kind.trim();
        if kind.is_empty() || kind.chars().count() > 24 {
            return Err(format!("自定义规则 {} 名称需为 1–24 个字符", index + 1));
        }
        if rule.prefix.trim().is_empty() && rule.regex.trim().is_empty() {
            return Err(format!("自定义规则 {} 需填写前缀或正则", index + 1));
        }
        if !rule.regex.trim().is_empty() {
            Regex::new(rule.regex.trim())
                .map_err(|err| format!("自定义规则 {} 正则无效：{err}", index + 1))?;
        }
    }
    if config.allowlist.len() > 500 {
        return Err("白名单最多 500 条".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cfg() -> SecurityConfig {
        SecurityConfig {
            enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn masks_secret_and_personal_in_json_and_restores() {
        let engine = SecurityEngine::ephemeral();
        let mut body = json!({
            "model": "gpt-test",
            "messages": [{
                "role": "user",
                "content": "key sk-proj-1234567890abcdefghij, mail li.wei@acme-corp.cn, phone 13800138000"
            }]
        });
        let out = engine.inspect_request(&cfg(), "openai", &mut body, 128);
        let GuardOutcome::Allow(Some(record)) = out else {
            panic!("expected allow with audit");
        };
        let text = body["messages"][0]["content"].as_str().unwrap();
        assert!(!text.contains("sk-proj-1234567890abcdefghij"));
        assert!(!text.contains("li.wei@acme-corp.cn"));
        assert!(!text.contains("13800138000"));
        assert!(text.contains("{{API_KEY_"));
        assert!(text.contains("{{EMAIL_"));
        assert!(text.contains("{{PHONE_"));
        assert_eq!(record.masked, 3);
        let mut response = json!({"choices":[{"message":{"content": text}}]});
        assert!(engine.restore_json_value(&mut response));
        let restored = response["choices"][0]["message"]["content"]
            .as_str()
            .unwrap();
        assert!(restored.contains("sk-proj-1234567890abcdefghij"));
        assert!(restored.contains("li.wei@acme-corp.cn"));
        assert!(restored.contains("13800138000"));
    }

    #[test]
    fn secret_field_is_masked_but_variables_are_not() {
        let engine = SecurityEngine::ephemeral();
        let mut body = json!({
            "env": {
                "DB_PASSWORD": "hunter2!secret",
                "password": "${DB_PASS}",
                "note": "value $HOME and <password> are variables"
            }
        });
        let GuardOutcome::Allow(Some(record)) =
            engine.inspect_request(&cfg(), "openai", &mut body, 100)
        else {
            panic!("expected allow");
        };
        assert!(body["env"]["DB_PASSWORD"]
            .as_str()
            .unwrap()
            .starts_with("{{SECRET_"));
        assert_eq!(body["env"]["password"], "${DB_PASS}");
        assert_eq!(record.masked, 1);
    }

    #[test]
    fn warn_action_sends_plain_and_counts() {
        let engine = SecurityEngine::ephemeral();
        let mut config = cfg();
        config.secrets_action = SecurityAction::Warn;
        let mut body = json!({"prompt": "use sk-proj-1234567890abcdefghij"});
        let GuardOutcome::Allow(Some(record)) =
            engine.inspect_request(&config, "openai", &mut body, 100)
        else {
            panic!("expected allow");
        };
        assert!(body["prompt"]
            .as_str()
            .unwrap()
            .contains("sk-proj-1234567890abcdefghij"));
        assert_eq!(record.warned, 1);
        assert_eq!(record.masked, 0);
    }

    #[test]
    fn block_action_rejects_without_leaking_value() {
        let engine = SecurityEngine::ephemeral();
        let mut config = cfg();
        config.personal_action = SecurityAction::Block;
        let mut body = json!({"prompt": "mail me at li.wei@acme-corp.cn"});
        let GuardOutcome::Block { record, message } =
            engine.inspect_request(&config, "openai", &mut body, 100)
        else {
            panic!("expected block");
        };
        assert_eq!(record.blocked, 1);
        assert!(message.contains("EMAIL"));
        assert!(!message.contains("li.wei@acme-corp.cn"));
    }

    #[test]
    fn allowlist_and_example_email_are_not_masked() {
        let engine = SecurityEngine::ephemeral();
        let mut config = cfg();
        config.allowlist = vec!["ops@acme.io".into()];
        let mut body = json!({"prompt": "ops@acme.io test@example.com li.wei@acme-corp.cn"});
        let GuardOutcome::Allow(Some(record)) =
            engine.inspect_request(&config, "openai", &mut body, 100)
        else {
            panic!("expected allow");
        };
        let text = body["prompt"].as_str().unwrap();
        assert!(text.contains("ops@acme.io"));
        assert!(text.contains("test@example.com"));
        assert!(!text.contains("li.wei@acme-corp.cn"));
        assert_eq!(record.masked, 1);
    }

    #[test]
    fn skips_configured_provider_and_disabled_is_noop() {
        let engine = SecurityEngine::ephemeral();
        let mut config = cfg();
        config.skipped_providers = vec!["ollama".into()];
        let mut body = json!({"prompt": "sk-proj-1234567890abcdefghij"});
        let GuardOutcome::Allow(None) = engine.inspect_request(&config, "ollama", &mut body, 100)
        else {
            panic!("expected skipped");
        };
        assert!(body["prompt"]
            .as_str()
            .unwrap()
            .contains("sk-proj-1234567890abcdefghij"));
        config.enabled = false;
        let mut body = json!({"prompt": "sk-proj-1234567890abcdefghij"});
        assert!(matches!(
            engine.inspect_request(&config, "openai", &mut body, 100),
            GuardOutcome::Allow(None)
        ));
    }

    #[test]
    fn code_egress_detects_many_files_and_blocks_when_configured() {
        let engine = SecurityEngine::ephemeral();
        let mut config = cfg();
        config.code_max_files = 2;
        config.code_action = SecurityAction::Block;
        let mut body = json!({
            "prompt": "diff --git a/src/a.rs b/src/a.rs\n...\ndiff --git a/src/b.rs b/src/b.rs\n..."
        });
        let GuardOutcome::Block { record, message } =
            engine.inspect_request(&config, "openai", &mut body, 200_000)
        else {
            panic!("expected code block");
        };
        assert_eq!(record.blocked, 1);
        assert!(message.contains("CODE_EGRESS"));
    }

    #[test]
    fn stream_restorer_handles_split_placeholder() {
        let engine = Arc::new(SecurityEngine::ephemeral());
        let placeholder = engine.placeholder_for("API_KEY", "sk-proj-1234567890abcdefghij");
        let (left, right) = placeholder.split_at(placeholder.len() / 2);
        let mut restorer = engine.stream_restorer();
        let mut out = restorer.feed("text:0", &format!("key {left}"));
        assert_eq!(out, "key ");
        out.push_str(&restorer.feed("text:0", &format!("{right} done")));
        assert_eq!(out, "key sk-proj-1234567890abcdefghij done");
    }

    #[test]
    fn stream_restorer_handles_placeholder_split_after_first_brace() {
        let engine = Arc::new(SecurityEngine::ephemeral());
        let placeholder = engine.placeholder_for("API_KEY", "sk-proj-1234567890abcdefghij");
        let (first, rest) = placeholder.split_at(1);
        let mut restorer = engine.stream_restorer();
        let mut out = restorer.feed("text:0", &format!("key {first}"));
        assert_eq!(out, "key ");
        out.push_str(&restorer.feed("text:0", &format!("{rest} done")));
        assert_eq!(out, "key sk-proj-1234567890abcdefghij done");
    }

    #[test]
    fn custom_rule_kinds_produce_restorable_placeholder_kinds() {
        assert_eq!(normalize_kind("123"), "K_123");
        assert_eq!(normalize_kind("x"), "K_X");
        let engine = SecurityEngine::ephemeral();
        let mut config = cfg();
        config.custom_rules = vec![agentx_config::SecurityRule {
            kind: "123".into(),
            prefix: "CORP-".into(),
            regex: String::new(),
        }];
        let mut body = json!({"prompt": "token CORP-abcdef123456"});
        let GuardOutcome::Allow(Some(_)) = engine.inspect_request(&config, "openai", &mut body, 64)
        else {
            panic!("expected custom rule mask");
        };
        let masked = body["prompt"].as_str().unwrap();
        assert!(masked.contains("{{K_123_"), "{masked}");
        assert!(engine.restore_text(masked).contains("CORP-abcdef123456"));
    }

    #[test]
    fn stream_restorer_restores_json_event_fields() {
        let engine = Arc::new(SecurityEngine::ephemeral());
        let placeholder = engine.placeholder_for("EMAIL", "li.wei@acme-corp.cn");
        let hidden = placeholder.replacen("{{", "{{\n", 1);
        let _ = hidden;
        let (left, right) = placeholder.split_at(6);
        let mut restorer = engine.stream_restorer();
        let mut first =
            json!({"choices":[{"index":0,"delta":{"content": format!("mail {left}")}}]});
        restorer.restore_json_value(&mut first, "");
        assert_eq!(first["choices"][0]["delta"]["content"], "mail ");
        let mut second = json!({"choices":[{"index":0,"delta":{"content": format!("{right}!")}}]});
        restorer.restore_json_value(&mut second, "");
        assert_eq!(
            second["choices"][0]["delta"]["content"],
            "li.wei@acme-corp.cn!"
        );
    }

    #[test]
    fn preview_uses_same_placeholder_without_touching_live_map() {
        let engine = SecurityEngine::ephemeral();
        let (out, record) = engine.preview(&cfg(), "mail li.wei@acme-corp.cn");
        assert!(out.contains("{{EMAIL_"));
        assert_eq!(record.masked, 1);
        assert_eq!(engine.restore_text(&out), out);
    }
}
