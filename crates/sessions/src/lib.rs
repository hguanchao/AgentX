//! Lightweight local session index for coding agents.
//!
//! AgentX reads session files that coding agents already keep on this machine
//! (Codex rollouts and Claude-style project transcripts) and aggregates their
//! token usage. Nothing is copied or uploaded. Conversation text is only read
//! on demand when a session's detail is opened.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;

const MAX_SESSIONS: usize = 2000;
const MAX_DETAIL_MESSAGES: usize = 60;
const MAX_MESSAGE_CHARS: usize = 4000;
/// Session details only show the latest messages; huge transcripts (200 MB+)
/// are read from an 8 MiB tail window instead of parsing the whole file.
const DETAIL_TAIL_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceKind {
    Codex,
    ClaudeStyle,
}

struct SourceDef {
    id: &'static str,
    label: &'static str,
    kind: SourceKind,
}

const SOURCE_DEFS: [SourceDef; 4] = [
    SourceDef {
        id: "codex",
        label: "Codex",
        kind: SourceKind::Codex,
    },
    SourceDef {
        id: "qoder-cn",
        label: "Qoder CN",
        kind: SourceKind::ClaudeStyle,
    },
    SourceDef {
        id: "claude-code",
        label: "Claude Code",
        kind: SourceKind::ClaudeStyle,
    },
    SourceDef {
        id: "qoder",
        label: "Qoder",
        kind: SourceKind::ClaudeStyle,
    },
];

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionUsage {
    /// Non-cached input tokens.
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// Visible token total: prompt (non-cached) + completion.
    pub total_tokens: u64,
    pub requests: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: String,
    pub agent: String,
    pub agent_label: String,
    pub title: String,
    #[serde(skip_serializing)]
    pub file_path: PathBuf,
    pub cwd: Option<String>,
    pub updated_at_ms: i64,
    pub models: Vec<String>,
    pub archived: bool,
    pub usage: SessionUsage,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSource {
    pub id: String,
    pub label: String,
    pub available: bool,
    pub session_count: usize,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionsPayload {
    pub sources: Vec<SessionSource>,
    pub sessions: Vec<SessionInfo>,
    pub scanned_at_ms: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionMessage {
    pub role: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionDetail {
    pub session: SessionInfo,
    pub messages: Vec<SessionMessage>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified_ns: u128,
}

struct CacheEntry {
    stamp: FileStamp,
    info: SessionInfo,
}

type SummaryCache = HashMap<(PathBuf, bool), CacheEntry>;

fn summary_cache() -> &'static Mutex<SummaryCache> {
    static CACHE: OnceLock<Mutex<SummaryCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let modified_ns = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some(FileStamp {
        len: meta.len(),
        modified_ns,
    })
}

fn cached_summary(key: &(PathBuf, bool), stamp: &FileStamp) -> Option<SessionInfo> {
    let cache = summary_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache
        .get(key)
        .filter(|entry| &entry.stamp == stamp)
        .map(|entry| entry.info.clone())
}

/// Scans all supported local agent session locations.
///
/// Parsed summaries are cached per file and reused until its size or
/// modification time changes, so switching pages does not re-read large
/// rollout files. Directory listings still run on every call to pick up new or
/// removed sessions.
pub fn list_sessions(now_ms: i64, disabled_sources: &[String]) -> SessionsPayload {
    let home = home_dir();
    let mut sources = Vec::with_capacity(SOURCE_DEFS.len());
    let mut sessions = Vec::new();
    let mut seen = HashSet::new();
    let mut next_cache = SummaryCache::new();

    for def in &SOURCE_DEFS {
        let (root, available) = source_root(def.id, &home);
        let enabled = !disabled_sources.iter().any(|id| id == def.id);
        let files = if available && enabled {
            session_files(def.kind, &root)
        } else {
            Vec::new()
        };

        let mut source_sessions = Vec::new();
        for (path, archived) in files {
            let Some(stamp) = file_stamp(&path) else {
                continue;
            };
            let cache_key = (path.clone(), archived);
            let summary = if let Some(cached) = cached_summary(&cache_key, &stamp) {
                Some(cached)
            } else {
                match def.kind {
                    SourceKind::Codex => parse_codex_summary(&path, archived),
                    SourceKind::ClaudeStyle => {
                        parse_claude_summary(&path, def.id, def.label, archived)
                    }
                }
            };
            let Some(summary) = summary else {
                continue;
            };
            next_cache.insert(
                cache_key,
                CacheEntry {
                    stamp,
                    info: summary.clone(),
                },
            );
            if !seen.insert((summary.agent.clone(), summary.id.clone())) {
                continue;
            }
            source_sessions.push(summary);
        }

        source_sessions.sort_by(|a, b| {
            b.updated_at_ms
                .cmp(&a.updated_at_ms)
                .then_with(|| b.usage.total_tokens.cmp(&a.usage.total_tokens))
        });
        let total_tokens = source_sessions.iter().map(|s| s.usage.total_tokens).sum();
        let session_count = source_sessions.len();
        sources.push(SessionSource {
            id: def.id.to_string(),
            label: def.label.to_string(),
            available,
            session_count,
            total_tokens,
        });
        sessions.extend(source_sessions);
    }

    sessions.sort_by(|a, b| {
        b.updated_at_ms
            .cmp(&a.updated_at_ms)
            .then_with(|| b.usage.total_tokens.cmp(&a.usage.total_tokens))
    });
    sessions.truncate(MAX_SESSIONS);
    *summary_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = next_cache;

    SessionsPayload {
        sources,
        sessions,
        scanned_at_ms: now_ms,
    }
}

/// Loads one session summary and its most recent readable text messages.
pub fn session_detail(agent: &str, id: &str) -> Option<SessionDetail> {
    let payload = list_sessions(now_ms(), &[]);
    let session = payload
        .sessions
        .into_iter()
        .find(|item| item.agent == agent && item.id == id)?;
    let kind = SOURCE_DEFS
        .iter()
        .find(|def| def.id == session.agent)
        .map(|def| def.kind)?;
    let (messages, truncated) = match kind {
        SourceKind::Codex => read_codex_messages(&session.file_path),
        SourceKind::ClaudeStyle => read_claude_messages(&session.file_path),
    };
    Some(SessionDetail {
        session,
        messages,
        truncated,
    })
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn home_dir() -> PathBuf {
    if let Some(profile) = non_empty_env("USERPROFILE") {
        return PathBuf::from(profile);
    }
    if let Some(home) = non_empty_env("HOME") {
        return PathBuf::from(home);
    }
    if let (Some(drive), Some(path)) = (non_empty_env("HOMEDRIVE"), non_empty_env("HOMEPATH")) {
        return PathBuf::from(format!("{drive}{path}"));
    }
    PathBuf::from(".")
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn source_root(id: &str, home: &Path) -> (PathBuf, bool) {
    let (env_name, default_dir) = match id {
        "codex" => ("CODEX_HOME", ".codex"),
        "claude-code" => ("CLAUDE_CONFIG_DIR", ".claude"),
        "qoder" => ("QODER_CONFIG_DIR", ".qoder"),
        "qoder-cn" => ("QODERCN_CONFIG_DIR", ".qoder-cn"),
        _ => return (home.to_path_buf(), false),
    };
    let root = non_empty_env(env_name)
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(default_dir));
    let available = root.is_dir();
    (root, available)
}

/// Returns `(file path, archived)` pairs for one source.
fn session_files(kind: SourceKind, root: &Path) -> Vec<(PathBuf, bool)> {
    match kind {
        SourceKind::Codex => {
            let mut files = Vec::new();
            collect_codex_jsonl(&root.join("sessions"), &mut files, true);
            let archived_dir = root.join("archived_sessions");
            if let Ok(entries) = std::fs::read_dir(&archived_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                        continue;
                    }
                    if is_codex_subagent_file(&path) {
                        continue;
                    }
                    if path.is_file() {
                        files.push((path, true));
                    }
                }
            }
            files
        }
        SourceKind::ClaudeStyle => {
            // Claude Code / Qoder keep main sessions at projects/<project>/<id>.jsonl.
            let mut files = Vec::new();
            let projects = root.join("projects");
            let Ok(projects) = std::fs::read_dir(&projects) else {
                return files;
            };
            for project in projects.flatten() {
                let project_dir = project.path();
                if !project_dir.is_dir() {
                    continue;
                }
                let Ok(entries) = std::fs::read_dir(&project_dir) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let path = entry.path();
                    if !path.is_file() || path.extension().and_then(|s| s.to_str()) != Some("jsonl")
                    {
                        continue;
                    }
                    files.push((path, false));
                }
            }
            files
        }
    }
}

fn collect_codex_jsonl(dir: &Path, out: &mut Vec<(PathBuf, bool)>, recursive: bool) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if recursive {
                collect_codex_jsonl(&path, out, true);
            }
            continue;
        }
        if path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
            continue;
        }
        if is_codex_subagent_file(&path) {
            continue;
        }
        out.push((path, false));
    }
}

/// Codex subagent rollouts append `_<uuid>` to the main session file name.
fn is_codex_subagent_file(path: &Path) -> bool {
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    stem.starts_with("rollout-") && stem.contains('_')
}

fn modified_ms(path: &Path) -> i64 {
    std::fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or_else(now_ms)
}

fn json_u64(value: Option<&Value>, key: &str) -> u64 {
    value
        .and_then(|object| object.get(key))
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

fn json_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn push_model(models: &mut Vec<String>, model: Option<&str>) {
    let Some(raw) = model.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    // Provider-prefixed ids and internal placeholders are noise in a model chain.
    let model = raw.rsplit('/').next().unwrap_or(raw).trim();
    if model.is_empty() || model.starts_with('<') {
        return;
    }
    if !models.iter().any(|item| item == model) {
        models.push(model.to_string());
    }
}

/// Returns at most `max` bytes from the start of a string without splitting a
/// UTF-8 character.
fn head_slice(value: &str, max: usize) -> &str {
    let mut end = value.len().min(max);
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

/// Extracts the first `"type":"..."` value from the start of a JSON line
/// without decoding large tool payloads.
fn head_type(line: &str) -> Option<&str> {
    let head = head_slice(line, 260);
    let key = head.find("\"type\"")?;
    let rest = &head[key + 6..];
    let colon = rest.find(':')?;
    let value = rest[colon + 1..].trim_start();
    let value = value.strip_prefix('"')?;
    let end = value.find('"')?;
    Some(&value[..end])
}

fn parse_codex_summary(path: &Path, archived: bool) -> Option<SessionInfo> {
    let file = File::open(path).ok()?;
    let mut id = codex_id_from_filename(path);
    let mut cwd: Option<String> = None;
    let mut models = Vec::new();
    let mut usage = SessionUsage::default();
    let mut first_title: Option<String> = None;

    let mut reader = BufReader::new(file);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let Ok(line) = std::str::from_utf8(&buf) else {
            continue;
        };
        if !line.trim_start().starts_with('{') {
            continue;
        }
        let head = head_slice(line, 260);
        let kind = head_type(line);
        let is_meta = kind == Some("session_meta") || head.contains("\"type\":\"session_meta\"");
        let is_turn = kind == Some("turn_context") || head.contains("\"type\":\"turn_context\"");
        let is_token = head.contains("\"token_count\"");
        let is_first_user_message = first_title.is_none()
            && head.contains("\"response_item\"")
            && head.contains("\"message\"")
            && head.contains("\"user\"");
        if !is_meta && !is_turn && !is_token && !is_first_user_message {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if is_first_user_message {
            if let Some((role, text)) = codex_message_from_value(&value) {
                if role == "user" {
                    let cleaned = clean_display_text("user", &text);
                    first_title = session_title_from_text(&cleaned);
                }
            }
        }
        let Some(payload) = value.get("payload") else {
            continue;
        };

        if is_meta {
            if let Some(meta_id) =
                json_str(payload, "id").or_else(|| json_str(payload, "session_id"))
            {
                id = meta_id.to_string();
            }
            if cwd.is_none() {
                cwd = json_str(payload, "cwd").map(str::to_string);
            }
        } else if is_turn {
            push_model(&mut models, json_str(payload, "model"));
        } else if is_token {
            if let Some(info) = payload.get("info") {
                if let Some(total) = info.get("total_token_usage") {
                    let input = json_u64(Some(total), "input_tokens");
                    let cached = json_u64(Some(total), "cached_input_tokens");
                    let cache_write = json_u64(Some(total), "cache_write_input_tokens");
                    let output = json_u64(Some(total), "output_tokens");
                    // Codex reports cached tokens as a subset of input_tokens.
                    let fresh_input = input.saturating_sub(cached);
                    usage = SessionUsage {
                        prompt_tokens: fresh_input,
                        completion_tokens: output,
                        cache_read_tokens: cached,
                        cache_write_tokens: cache_write,
                        total_tokens: fresh_input.saturating_add(output),
                        requests: usage.requests.saturating_add(1),
                    };
                }
            }
        }
    }

    if id.is_empty() {
        return None;
    }
    let title = first_title
        .or_else(|| {
            cwd.as_deref()
                .and_then(|path| Path::new(path).file_name())
                .and_then(|name| name.to_str())
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| id.clone());
    Some(SessionInfo {
        id,
        agent: "codex".to_string(),
        agent_label: "Codex".to_string(),
        title,
        file_path: path.to_path_buf(),
        cwd,
        updated_at_ms: modified_ms(path),
        models,
        archived,
        usage,
    })
}

fn codex_id_from_filename(path: &Path) -> String {
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return String::new();
    };
    if stem.len() >= 36 {
        let tail = &stem[stem.len() - 36..];
        if tail.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
            return tail.to_string();
        }
    }
    stem.to_string()
}

fn parse_claude_summary(
    path: &Path,
    agent: &str,
    agent_label: &str,
    archived: bool,
) -> Option<SessionInfo> {
    let file = File::open(path).ok()?;
    let mut id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string();
    let mut cwd: Option<String> = None;
    let mut custom_title: Option<String> = None;
    let mut ai_title: Option<String> = None;
    let mut summary_title: Option<String> = None;
    let mut models = Vec::new();
    let mut usage = SessionUsage::default();
    let mut seen_usage_ids = HashSet::new();

    let mut reader = BufReader::new(file);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let Ok(line) = std::str::from_utf8(&buf) else {
            continue;
        };
        let trimmed = line.trim_start();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Some(kind) = head_type(trimmed) else {
            continue;
        };
        if !matches!(
            kind,
            "assistant"
                | "ai-title"
                | "custom-title"
                | "summary"
                | "workspace-directories"
                | "runtime-config"
        ) {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        match kind {
            "assistant" => {
                if let Some(session_id) = json_str(&value, "sessionId") {
                    id = session_id.to_string();
                }
                if cwd.is_none() {
                    cwd = json_str(&value, "cwd").map(str::to_string);
                }
                let Some(message) = value.get("message") else {
                    continue;
                };
                push_model(&mut models, json_str(message, "model"));
                let Some(usage_value) = message.get("usage") else {
                    continue;
                };
                let dedupe_key = json_str(message, "id")
                    .map(str::to_string)
                    .or_else(|| {
                        usage_value
                            .get("request_id")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .or_else(|| json_str(&value, "uuid").map(str::to_string));
                if let Some(key) = dedupe_key {
                    if !seen_usage_ids.insert(key) {
                        continue;
                    }
                }
                let input = json_u64(Some(usage_value), "input_tokens");
                let output = json_u64(Some(usage_value), "output_tokens");
                let cache_read = json_u64(Some(usage_value), "cache_read_input_tokens");
                let cache_write = json_u64(Some(usage_value), "cache_creation_input_tokens");
                usage.prompt_tokens = usage.prompt_tokens.saturating_add(input);
                usage.completion_tokens = usage.completion_tokens.saturating_add(output);
                usage.cache_read_tokens = usage.cache_read_tokens.saturating_add(cache_read);
                usage.cache_write_tokens = usage.cache_write_tokens.saturating_add(cache_write);
                usage.total_tokens = usage
                    .total_tokens
                    .saturating_add(input.saturating_add(output));
                usage.requests = usage.requests.saturating_add(1);
            }
            "ai-title" => {
                if let Some(title) = json_str(&value, "aiTitle") {
                    ai_title = Some(title.to_string());
                }
            }
            "custom-title" => {
                if let Some(title) = json_str(&value, "customTitle") {
                    custom_title = Some(title.to_string());
                }
            }
            "summary" => {
                if let Some(title) = json_str(&value, "summary") {
                    summary_title = Some(title.to_string());
                }
            }
            "workspace-directories" | "runtime-config" => {
                if id.is_empty() {
                    if let Some(session_id) = json_str(&value, "sessionId") {
                        id = session_id.to_string();
                    }
                }
                if cwd.is_none() {
                    if let Some(directories) = value.get("directories").and_then(Value::as_array) {
                        cwd = directories
                            .iter()
                            .find_map(Value::as_str)
                            .map(str::to_string);
                    }
                }
            }
            _ => {}
        }
    }

    if id.is_empty() {
        return None;
    }
    let title = custom_title
        .or(ai_title)
        .or(summary_title)
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| id.clone());
    Some(SessionInfo {
        id,
        agent: agent.to_string(),
        agent_label: agent_label.to_string(),
        title,
        file_path: path.to_path_buf(),
        cwd,
        updated_at_ms: modified_ms(path),
        models,
        archived,
        usage,
    })
}

fn truncate_text(text: &str) -> String {
    let mut out = text.trim().to_string();
    if out.chars().count() > MAX_MESSAGE_CHARS {
        out = out.chars().take(MAX_MESSAGE_CHARS).collect::<String>();
        out.push('…');
    }
    out
}

fn remove_xml_blocks(input: &str, tag: &str, drop_content: bool) -> String {
    let open_prefix = format!("<{tag}");
    let close_tag = format!("</{tag}>");
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(rel) = rest.find(&open_prefix) {
        let after = &rest[rel + open_prefix.len()..];
        let boundary_ok = after
            .chars()
            .next()
            .is_none_or(|ch| ch.is_whitespace() || ch == '>' || ch == '/');
        if !boundary_ok {
            let cut = rel + open_prefix.len();
            out.push_str(&rest[..cut]);
            rest = &rest[cut..];
            continue;
        }
        out.push_str(&rest[..rel]);
        let Some(gt) = rest[rel..].find('>') else {
            rest = &rest[rel..];
            break;
        };
        let open_end = rel + gt + 1;
        let self_closing = rest[rel..open_end]
            .trim_end_matches('>')
            .trim_end()
            .ends_with('/');
        if self_closing || !drop_content {
            rest = &rest[open_end..];
            if let Some(close) = rest.find(&close_tag) {
                if !drop_content {
                    out.push_str(&rest[..close]);
                }
                rest = &rest[close + close_tag.len()..];
                if let Some(tail) = rest.strip_prefix('\n') {
                    rest = tail;
                }
            }
            continue;
        }
        if let Some(close_rel) = rest[open_end..].find(&close_tag) {
            let after_close = open_end + close_rel + close_tag.len();
            rest = &rest[after_close..];
            if let Some(tail) = rest.strip_prefix('\n') {
                rest = tail;
            }
        } else {
            rest = rest[open_end..]
                .split_once('\n')
                .map(|(_, tail)| tail)
                .unwrap_or("");
        }
    }
    out.push_str(rest);
    out
}

fn clean_display_text(role: &str, text: &str) -> String {
    let trimmed_start = text.trim_start();
    if trimmed_start.starts_with("::browser-") {
        return String::new();
    }
    let mut body = text.to_string();
    if role == "user" {
        for marker in ["## My request for Codex:", "## My request:"] {
            if let Some(pos) = body.find(marker) {
                body = body[pos + marker.len()..].to_string();
                break;
            }
        }
        for tag in [
            "environment_context",
            "system-reminder",
            "permissions instructions",
            "collaboration_mode",
            "user_instructions",
            "INSTRUCTIONS",
        ] {
            body = remove_xml_blocks(&body, tag, true);
        }
        body = remove_xml_blocks(&body, "image", false);
        let mut lines = Vec::new();
        let mut skip_path_line = false;
        for line in body.lines() {
            let trimmed = line.trim();
            if trimmed == "# Files mentioned by the user:" {
                continue;
            }
            if trimmed.starts_with("## codex-clipboard-") {
                skip_path_line = true;
                continue;
            }
            if skip_path_line {
                skip_path_line = false;
                let looks_like_path = trimmed.len() > 2
                    && trimmed.as_bytes().get(1) == Some(&b':')
                    && (trimmed.contains('\\') || trimmed.contains('/'));
                if looks_like_path {
                    continue;
                }
            }
            if trimmed.starts_with("Image attachment:") || trimmed.starts_with("## My request") {
                continue;
            }
            lines.push(line.trim_end());
        }
        body = lines.join("\n");
    }
    while body.contains("\n\n\n") {
        body = body.replace("\n\n\n", "\n\n");
    }
    body.trim().to_string()
}

fn session_title_from_text(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let cleaned = line
        .trim_start_matches(|ch: char| ch == '#' || ch == '-' || ch == '*' || ch.is_whitespace())
        .trim();
    if cleaned.is_empty()
        || matches!(
            cleaned.to_ascii_lowercase().as_str(),
            "继续" | "继续吧" | "好" | "好的" | "ok" | "hi" | "hello" | "你好"
        )
    {
        return None;
    }
    let mut title: String = cleaned.chars().take(48).collect();
    if cleaned.chars().count() > 48 {
        title.push('…');
    }
    Some(title)
}

fn push_message(messages: &mut Vec<SessionMessage>, role: &str, text: &str) {
    let cleaned = clean_display_text(role, text);
    let text = cleaned.trim();
    if text.is_empty() {
        return;
    }
    messages.push(SessionMessage {
        role: role.to_string(),
        text: truncate_text(text),
    });
}

fn finish_messages(mut messages: Vec<SessionMessage>) -> (Vec<SessionMessage>, bool) {
    let truncated = messages.len() > MAX_DETAIL_MESSAGES;
    if truncated {
        messages = messages.split_off(messages.len() - MAX_DETAIL_MESSAGES);
    }
    (messages, truncated)
}

/// Opens the file positioned at the last `DETAIL_TAIL_BYTES` (or the start for
/// smaller files). Returns `true` when the beginning was skipped.
/// Opens the file positioned at the last `DETAIL_TAIL_BYTES`, skipping the
/// partial first line produced by seeking into the middle of a line.
fn open_tail_reader(path: &Path) -> Option<BufReader<File>> {
    let mut file = File::open(path).ok()?;
    file.seek(SeekFrom::End(-(DETAIL_TAIL_BYTES as i64))).ok()?;
    let mut reader = BufReader::new(file);
    let mut discard = Vec::new();
    if reader.read_until(b'\n', &mut discard).ok()? == 0 {
        return None;
    }
    Some(reader)
}

fn read_codex_reader(mut reader: BufReader<File>) -> Vec<SessionMessage> {
    let mut messages = Vec::new();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        if let Ok(line) = std::str::from_utf8(&buf) {
            push_codex_message_line(line, &mut messages);
        }
    }
    messages
}

fn read_claude_reader(mut reader: BufReader<File>) -> Vec<SessionMessage> {
    let mut messages = Vec::new();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        if let Ok(line) = std::str::from_utf8(&buf) {
            push_claude_message_line(line, &mut messages);
        }
    }
    messages
}

fn codex_message_from_value(value: &Value) -> Option<(&'static str, String)> {
    let payload = value.get("payload")?;
    if payload.get("type").and_then(Value::as_str) != Some("message") {
        return None;
    }
    let role = match payload.get("role").and_then(Value::as_str) {
        Some("user") => "user",
        Some("assistant") => "assistant",
        _ => return None,
    };
    let blocks = payload.get("content").and_then(Value::as_array)?;
    let mut text = String::new();
    for block in blocks {
        let kind = block.get("type").and_then(Value::as_str).unwrap_or("");
        if kind == "input_text" || kind == "output_text" || kind == "text" {
            if let Some(part) = block.get("text").and_then(Value::as_str) {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(part);
            }
        }
    }
    let trimmed_text = text.trim();
    if trimmed_text.starts_with("<environment_context")
        || trimmed_text.starts_with("<permissions instructions")
        || trimmed_text.starts_with("<collaboration_mode")
        || trimmed_text.starts_with("<user_instructions")
        || trimmed_text.starts_with("<INSTRUCTIONS>")
        || trimmed_text.starts_with("<turn_aborted>")
        || trimmed_text.starts_with("# AGENTS.md instructions")
    {
        return None;
    }
    Some((role, trimmed_text.to_string()))
}

fn push_codex_message_line(line: &str, messages: &mut Vec<SessionMessage>) {
    let trimmed = line.trim_start();
    if !trimmed.starts_with('{') {
        return;
    }
    let head = head_slice(trimmed, 260);
    if !head.contains("\"response_item\"") || !head.contains("\"message\"") {
        return;
    }
    let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
        return;
    };
    if let Some((role, text)) = codex_message_from_value(&value) {
        push_message(messages, role, &text);
    }
}

fn read_codex_messages(path: &Path) -> (Vec<SessionMessage>, bool) {
    let Ok(file) = File::open(path) else {
        return (Vec::new(), false);
    };
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    if len > DETAIL_TAIL_BYTES {
        if let Some(reader) = open_tail_reader(path) {
            let tail = read_codex_reader(reader);
            let (tail, _) = finish_messages(tail);
            if tail.len() >= MAX_DETAIL_MESSAGES {
                return (tail, true);
            }
        }
    }
    finish_messages(read_codex_reader(BufReader::new(file)))
}

fn push_claude_message_line(line: &str, messages: &mut Vec<SessionMessage>) {
    let trimmed = line.trim_start();
    if !trimmed.starts_with('{') {
        return;
    }
    let Some(kind) = head_type(trimmed) else {
        return;
    };
    if kind != "user" && kind != "assistant" {
        return;
    }
    let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
        return;
    };
    if value.get("isMeta").and_then(Value::as_bool) == Some(true)
        || value.get("isSidechain").and_then(Value::as_bool) == Some(true)
        || value.get("isCompactSummary").and_then(Value::as_bool) == Some(true)
    {
        return;
    }
    let Some(message) = value.get("message") else {
        return;
    };
    let text = claude_text(message);
    let role = if kind == "assistant" {
        "assistant"
    } else {
        "user"
    };
    push_message(messages, role, &text);
}

fn read_claude_messages(path: &Path) -> (Vec<SessionMessage>, bool) {
    let Ok(file) = File::open(path) else {
        return (Vec::new(), false);
    };
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    if len > DETAIL_TAIL_BYTES {
        if let Some(reader) = open_tail_reader(path) {
            let tail = read_claude_reader(reader);
            let (tail, _) = finish_messages(tail);
            if tail.len() >= MAX_DETAIL_MESSAGES {
                return (tail, true);
            }
        }
    }
    finish_messages(read_claude_reader(BufReader::new(file)))
}

fn claude_text(message: &Value) -> String {
    let Some(content) = message.get("content") else {
        return String::new();
    };
    if let Some(text) = content.as_str() {
        return text.to_string();
    }
    let Some(blocks) = content.as_array() else {
        return String::new();
    };
    let mut out = String::new();
    for block in blocks {
        if block.get("type").and_then(Value::as_str) != Some("text") {
            continue;
        }
        if let Some(text) = block.get("text").and_then(Value::as_str) {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(text);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_file(path: &Path, lines: &[&str]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut file = File::create(path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
    }

    #[test]
    fn codex_rollouts_aggregate_cumulative_usage_and_models() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("rollout-2026-12-29T22-18-05-01a2c207-f6ad-7a53-8cf4-2ddd24b5d8f3.jsonl");
        write_file(
            &path,
            &[
                r#"{"timestamp":"2026-12-29T22:18:05Z","type":"session_meta","payload":{"id":"01a2c207-f6ad-7a53-8cf4-2ddd24b5d8f3","cwd":"E:\\Projects\\TickMate"}}"#,
                r#"{"timestamp":"2026-12-29T22:18:06Z","type":"turn_context","payload":{"model":"gpt-6.3-astra"}}"#,
                r#"{"timestamp":"2026-12-29T22:18:07Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"cached_input_tokens":600,"cache_write_input_tokens":20,"output_tokens":100,"total_tokens":1100}}}}"#,
                r#"{"timestamp":"2026-12-29T22:18:08Z","type":"turn_context","payload":{"model":"gpt-6.3-astra-mini"}}"#,
                r#"{"timestamp":"2026-12-29T22:18:09Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":2000,"cached_input_tokens":1500,"cache_write_input_tokens":20,"output_tokens":250,"total_tokens":2250}}}}"#,
            ],
        );
        let summary = parse_codex_summary(&path, false).unwrap();
        assert_eq!(summary.id, "01a2c207-f6ad-7a53-8cf4-2ddd24b5d8f3");
        assert_eq!(summary.cwd.as_deref(), Some("E:\\Projects\\TickMate"));
        assert_eq!(summary.models, vec!["gpt-6.3-astra", "gpt-6.3-astra-mini"]);
        assert_eq!(summary.usage.prompt_tokens, 500);
        assert_eq!(summary.usage.completion_tokens, 250);
        assert_eq!(summary.usage.cache_read_tokens, 1500);
        assert_eq!(summary.usage.cache_write_tokens, 20);
        assert_eq!(summary.usage.total_tokens, 750);
        assert_eq!(summary.usage.requests, 2);
    }

    #[test]
    fn claude_style_usage_dedupes_by_message_id_and_reads_titles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-1.jsonl");
        write_file(
            &path,
            &[
                r#"{"type":"workspace-directories","sessionId":"session-1","directories":["E:\\Projects\\Demo"]}"#,
                r#"{"type":"user","uuid":"u1","sessionId":"session-1","cwd":"E:\\Projects\\Demo","message":{"role":"user","content":"hello"}}"#,
                r#"{"type":"assistant","uuid":"a1","sessionId":"session-1","cwd":"E:\\Projects\\Demo","message":{"id":"m1","role":"assistant","model":"deepseek-v4.1-flash","content":[{"type":"text","text":"hi"}],"usage":{"input_tokens":100,"output_tokens":20,"cache_read_input_tokens":50,"cache_creation_input_tokens":10,"request_id":"r1"}}}"#,
                r#"{"type":"assistant","uuid":"a1-dup","sessionId":"session-1","message":{"id":"m1","role":"assistant","model":"deepseek-v4.1-flash","content":[],"usage":{"input_tokens":100,"output_tokens":20,"cache_read_input_tokens":50,"cache_creation_input_tokens":10,"request_id":"r1"}}}"#,
                r#"{"type":"assistant","uuid":"a2","sessionId":"session-1","message":{"id":"m2","role":"assistant","model":"deepseek-v4.1-flash","content":[{"type":"text","text":"done"}],"usage":{"input_tokens":200,"output_tokens":30,"cache_read_input_tokens":150,"cache_creation_input_tokens":0,"request_id":"r2"}}}"#,
                r#"{"type":"ai-title","sessionId":"session-1","aiTitle":"修复登录流程"}"#,
            ],
        );
        let summary = parse_claude_summary(&path, "qoder-cn", "Qoder CN", false).unwrap();
        assert_eq!(summary.id, "session-1");
        assert_eq!(summary.title, "修复登录流程");
        assert_eq!(summary.cwd.as_deref(), Some("E:\\Projects\\Demo"));
        assert_eq!(summary.usage.prompt_tokens, 300);
        assert_eq!(summary.usage.completion_tokens, 50);
        assert_eq!(summary.usage.cache_read_tokens, 200);
        assert_eq!(summary.usage.cache_write_tokens, 10);
        assert_eq!(summary.usage.total_tokens, 350);
        assert_eq!(summary.usage.requests, 2);

        let (messages, truncated) = read_claude_messages(&path);
        assert!(!truncated);
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0].role, "user");
        assert_eq!(messages[0].text, "hello");
        assert_eq!(messages[2].text, "done");
    }

    #[test]
    fn codex_detail_skips_environment_context_and_reads_messages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("rollout-2026-12-29T22-18-05-01a2c207-f6ad-7a53-8cf4-2ddd24b5d8f3.jsonl");
        write_file(
            &path,
            &[
                r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>cwd</environment_context>"}]}}"#,
                r##"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"# AGENTS.md instructions for E:\\Demo\n<INSTRUCTIONS>rules</INSTRUCTIONS>"}]}}"##,
                r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"修复这个问题"}]}}"#,
                r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"已修复"}]}}"#,
            ],
        );
        let (messages, _) = read_codex_messages(&path);
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].text, "修复这个问题");
        assert_eq!(messages[1].role, "assistant");
    }

    #[test]
    fn large_transcript_detail_reads_latest_messages_from_tail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout-large.jsonl");
        let padding = "x".repeat(130_000);
        let mut content = String::with_capacity(10 * 1024 * 1024);
        for index in 0..70 {
            content.push_str(&format!(
                "{{\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"{index} {padding}\"}}]}}}}\n"
            ));
        }
        content.push_str(
            "{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"latest\"}]}}\n",
        );
        std::fs::write(&path, content).unwrap();

        let (messages, truncated) = read_codex_messages(&path);
        assert!(truncated);
        assert_eq!(messages.len(), MAX_DETAIL_MESSAGES);
        assert_eq!(messages.last().unwrap().text, "latest");
        assert_eq!(messages.last().unwrap().role, "assistant");
    }

    #[test]
    fn codex_wrappers_and_internal_messages_are_cleaned_for_display() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("rollout-2026-12-29T22-18-05-01a2c207-f6ad-7a53-8cf4-2ddd24b5d8f3.jsonl");
        write_file(
            &path,
            &[
                r#"{"type":"session_meta","payload":{"id":"01a2c207-f6ad-7a53-8cf4-2ddd24b5d8f3","cwd":"E:\\Projects\\Demo"}}"#,
                r##"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"# Files mentioned by the user:\n## codex-clipboard-4f25.png: C:/Users/Chao/AppData/Local/Temp/codex-clipboard-4f25.png\nImage attachment: true\n\n## My request:\n这种场景建模怎么做出来的\n<image name=\"[Image #1]\" path=\"C:\\Temp\\x.png\"></image>"}]}}"##,
                r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"::browser-complete{title=\"检查了网页\"}"}]}}"#,
                r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"可以这样做"}]}}"#,
            ],
        );
        let summary = parse_codex_summary(&path, false).unwrap();
        assert_eq!(summary.title, "这种场景建模怎么做出来的");
        let (messages, _) = read_codex_messages(&path);
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].text, "这种场景建模怎么做出来的");
        assert_eq!(messages[1].text, "可以这样做");
        assert!(!messages
            .iter()
            .any(|message| message.text.contains("C:/Users/")
                || message.text.contains("Image attachment")));
    }
}
