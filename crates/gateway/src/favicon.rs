//! Discovers and caches the website icon (favicon) of API providers.
//!
//! Resolution follows the same practical order as Magpie:
//! 1. Probe `/api/status`; new-api / one-api relay panels report their own
//!    `logo` there and must not fall back to the panel's shared `/favicon.ico`
//!    or `/logo.png`.
//! 2. For regular sites, read `<link rel="icon">` entries from the home page
//!    (head before body, SVG before raster, sizes near 64px first), then try
//!    `/favicon.ico`.
//! 3. If the API host has no icon, try its parent domains down to the
//!    registrable domain (never a bare public suffix such as `com.cn`).
//!
//! Only public HTTP(S) hosts are contacted, icon payloads are capped and
//! validated as images, and results are cached in memory and on disk.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Read as _;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agentx_config::{AuthMode, ProviderConfig};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use reqwest::header::{ACCEPT, ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_TYPE, USER_AGENT};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use url::Url;

const MAX_ICON_BYTES: usize = 512 * 1024;
const MAX_PAGE_BYTES: usize = 512 * 1024;
const MAX_STATUS_BYTES: usize = 256 * 1024;
const MAX_CANDIDATES: usize = 12;
const MAX_DOMAIN_DEPTH: usize = 6;
const ICON_TIMEOUT: Duration = Duration::from_secs(8);
const PAGE_TIMEOUT: Duration = Duration::from_secs(10);
const STATUS_TIMEOUT: Duration = Duration::from_secs(5);
const OVERALL_TIMEOUT: Duration = Duration::from_secs(15);
const FAILURE_TTL: Duration = Duration::from_secs(30);
const CACHE_TTL_SECS: u64 = 7 * 24 * 60 * 60;
const CONCURRENT_FETCHES: usize = 10;
const CACHE_VERSION: &str = "v1";

fn cache_source(base_url: &str) -> String {
    format!("{CACHE_VERSION}|{}", base_url.trim())
}

#[derive(Clone)]
pub(crate) struct ProviderFavicon {
    pub content_type: String,
    pub bytes: Arc<Vec<u8>>,
}

#[derive(Clone)]
struct MemEntry {
    source: String,
    content_type: String,
    bytes: Arc<Vec<u8>>,
    fetched_at: u64,
}

struct FailureEntry {
    source: String,
    at: Instant,
}

#[derive(Serialize, Deserialize)]
struct DiskEntry {
    source: String,
    content_type: String,
    data: String,
    fetched_at: u64,
}

/// Per-provider favicon resolver with memory and disk caches.
pub(crate) struct FaviconCache {
    dir: PathBuf,
    memory: Mutex<HashMap<String, MemEntry>>,
    failures: Mutex<HashMap<String, FailureEntry>>,
    gate: Arc<Semaphore>,
}

impl FaviconCache {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            memory: Mutex::new(HashMap::new()),
            failures: Mutex::new(HashMap::new()),
            gate: Arc::new(Semaphore::new(CONCURRENT_FETCHES)),
        }
    }

    /// Returns the provider's icon, fetching and caching it when needed.
    pub(crate) async fn get(
        &self,
        http: &Client,
        provider: &ProviderConfig,
        refresh: bool,
    ) -> Result<ProviderFavicon, String> {
        if provider.auth_mode == AuthMode::Subscription {
            return Err("订阅供应商使用内置标识".into());
        }
        let provider_id = provider.id.as_str();
        let base_url = provider.base_url.trim().to_string();
        if base_url.is_empty() {
            return Err("未配置 Base URL".into());
        }
        let source = cache_source(&base_url);

        if refresh {
            self.forget(provider_id);
        } else {
            if let Some(icon) = self.memory_get(provider_id, &source) {
                return Ok(icon);
            }
            if let Some(icon) = self.disk_get(provider_id, &source).await {
                self.memory_store(provider_id, &source, &icon, now_secs());
                return Ok(icon);
            }
            if self.failure_blocked(provider_id, &source) {
                return Err("图标获取失败，请稍后重试".into());
            }
        }

        let permit = self
            .gate
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| "图标获取队列不可用".to_string())?;

        if !refresh {
            if let Some(icon) = self.memory_get(provider_id, &source) {
                return Ok(icon);
            }
            if self.failure_blocked(provider_id, &source) {
                return Err("图标获取失败，请稍后重试".into());
            }
        }

        let fetched = match tokio::time::timeout(
            OVERALL_TIMEOUT,
            fetch_favicon(http, &base_url, false),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => Err("获取网站图标超时".into()),
        };
        drop(permit);

        match fetched {
            Ok((bytes, content_type)) => {
                let icon = ProviderFavicon {
                    content_type,
                    bytes: Arc::new(bytes),
                };
                let fetched_at = now_secs();
                self.memory_store(provider_id, &source, &icon, fetched_at);
                self.clear_failure(provider_id);
                if let Err(err) = self
                    .disk_store(provider_id, &source, &icon, fetched_at)
                    .await
                {
                    tracing::debug!(provider = provider_id, %err, "写入供应商图标缓存失败");
                }
                Ok(icon)
            }
            Err(err) => {
                self.failures
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .insert(
                        provider_id.to_string(),
                        FailureEntry {
                            source,
                            at: Instant::now(),
                        },
                    );
                Err(err)
            }
        }
    }

    /// Drops cached data for a removed or renamed provider.
    pub(crate) async fn remove(&self, provider_id: &str) {
        self.forget(provider_id);
        let _ = tokio::fs::remove_file(self.disk_path(provider_id)).await;
    }

    fn forget(&self, provider_id: &str) {
        self.memory
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(provider_id);
        self.failures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(provider_id);
    }

    fn clear_failure(&self, provider_id: &str) {
        self.failures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(provider_id);
    }

    fn memory_get(&self, provider_id: &str, source: &str) -> Option<ProviderFavicon> {
        let mut map = self
            .memory
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = map.get(provider_id) {
            if entry.source == source && is_fresh(entry.fetched_at) {
                return Some(ProviderFavicon {
                    content_type: entry.content_type.clone(),
                    bytes: Arc::clone(&entry.bytes),
                });
            }
        }
        map.remove(provider_id);
        None
    }

    fn memory_store(
        &self,
        provider_id: &str,
        source: &str,
        icon: &ProviderFavicon,
        fetched_at: u64,
    ) {
        self.memory
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(
                provider_id.to_string(),
                MemEntry {
                    source: source.to_string(),
                    content_type: icon.content_type.clone(),
                    bytes: Arc::clone(&icon.bytes),
                    fetched_at,
                },
            );
    }

    fn failure_blocked(&self, provider_id: &str, source: &str) -> bool {
        let mut map = self
            .failures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = map.get(provider_id) {
            if entry.source == source && entry.at.elapsed() < FAILURE_TTL {
                return true;
            }
        }
        map.remove(provider_id);
        false
    }

    fn disk_path(&self, provider_id: &str) -> PathBuf {
        self.dir.join(format!("{}.json", short_hash(provider_id)))
    }

    async fn disk_get(&self, provider_id: &str, source: &str) -> Option<ProviderFavicon> {
        let raw = tokio::fs::read(self.disk_path(provider_id)).await.ok()?;
        let entry: DiskEntry = serde_json::from_slice(&raw).ok()?;
        if entry.source != source || !is_fresh(entry.fetched_at) {
            return None;
        }
        let bytes = B64.decode(entry.data.as_bytes()).ok()?;
        if bytes.is_empty() || bytes.len() > MAX_ICON_BYTES {
            return None;
        }
        detect_image_type(&bytes, &entry.content_type)?;
        Some(ProviderFavicon {
            content_type: entry.content_type,
            bytes: Arc::new(bytes),
        })
    }

    async fn disk_store(
        &self,
        provider_id: &str,
        source: &str,
        icon: &ProviderFavicon,
        fetched_at: u64,
    ) -> Result<(), String> {
        tokio::fs::create_dir_all(&self.dir)
            .await
            .map_err(|err| format!("创建图标缓存目录失败：{err}"))?;
        let payload = DiskEntry {
            source: source.to_string(),
            content_type: icon.content_type.clone(),
            data: B64.encode(icon.bytes.as_slice()),
            fetched_at,
        };
        let bytes = serde_json::to_vec(&payload).map_err(|err| err.to_string())?;
        tokio::fs::write(self.disk_path(provider_id), bytes)
            .await
            .map_err(|err| format!("写入图标缓存失败：{err}"))
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn is_fresh(fetched_at: u64) -> bool {
    now_secs().saturating_sub(fetched_at) < CACHE_TTL_SECS
}

fn short_hash(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(32);
    for byte in &digest[..16] {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn user_agent() -> String {
    format!("agentx/{}", env!("CARGO_PKG_VERSION"))
}

enum SiteOutcome {
    Found(ProviderFavicon),
    PanelWithoutIcon,
    NoIcon,
}

struct PanelInfo {
    logo: Option<String>,
}

struct PageInfo {
    icons: Vec<String>,
    looks_like_panel: bool,
}

/// Finds the site icon for a provider base URL.
pub(crate) async fn fetch_favicon(
    http: &Client,
    base_url: &str,
    allow_private: bool,
) -> Result<(Vec<u8>, String), String> {
    let sites = favicon_sites(base_url, allow_private)?;
    for site in sites {
        match site_icon(http, &site, allow_private).await {
            SiteOutcome::Found(icon) => {
                return Ok((icon.bytes.as_ref().clone(), icon.content_type));
            }
            SiteOutcome::PanelWithoutIcon => {
                return Err("站点未提供独立图标".into());
            }
            SiteOutcome::NoIcon => {}
        }
    }
    Err("未找到网站图标".into())
}

async fn site_icon(http: &Client, site: &str, allow_private: bool) -> SiteOutcome {
    let (status_panel, page) =
        tokio::join!(fetch_panel_status(http, site), fetch_page_info(http, site));
    let is_panel = status_panel.is_some() || page.looks_like_panel;
    if is_panel {
        let mut candidates: Vec<String> = Vec::new();
        if let Some(logo) = status_panel.and_then(|panel| panel.logo) {
            candidates.push(logo);
        }
        for candidate in page.icons {
            if is_default_panel_icon(&candidate) || candidates.contains(&candidate) {
                continue;
            }
            candidates.push(candidate);
        }
        for candidate in candidates.iter().take(MAX_CANDIDATES) {
            if let Ok(icon) = fetch_icon(http, candidate, allow_private).await {
                return SiteOutcome::Found(icon);
            }
        }
        return SiteOutcome::PanelWithoutIcon;
    }

    let mut candidates = page.icons;
    let fallback = format!("{}/favicon.ico", site.trim_end_matches('/'));
    if !candidates.contains(&fallback) {
        candidates.push(fallback);
    }
    for candidate in candidates.iter().take(MAX_CANDIDATES) {
        if let Ok(icon) = fetch_icon(http, candidate, allow_private).await {
            return SiteOutcome::Found(icon);
        }
    }
    SiteOutcome::NoIcon
}

fn is_default_panel_icon(candidate: &str) -> bool {
    let Ok(url) = Url::parse(candidate) else {
        return false;
    };
    matches!(
        url.path().to_ascii_lowercase().as_str(),
        "/favicon.ico" | "/logo.png"
    )
}

async fn fetch_panel_status(http: &Client, site: &str) -> Option<PanelInfo> {
    let url = format!("{}/api/status", site.trim_end_matches('/'));
    let response = http
        .get(url)
        .header(ACCEPT, "application/json")
        .header(ACCEPT_ENCODING, "gzip")
        .header(USER_AGENT, user_agent())
        .timeout(STATUS_TIMEOUT)
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let base = response.url().clone();
    let body = read_limited(response, MAX_STATUS_BYTES).await.ok()?;
    parse_panel_status(&body, &base)
}

fn parse_panel_status(body: &[u8], base: &Url) -> Option<PanelInfo> {
    let value: Value = serde_json::from_slice(body).ok()?;
    if value.get("success").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let data = value.get("data")?.as_object()?;
    // new-api / one-api identify themselves with `system_name`; without it a
    // relay's generic /api/status response is not a panel marker.
    data.get("system_name").and_then(Value::as_str)?;
    let raw_logo = data
        .get("logo")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let logo = if raw_logo.is_empty() {
        None
    } else if raw_logo.starts_with("data:") {
        Some(raw_logo.to_string())
    } else {
        Url::parse(raw_logo)
            .ok()
            .or_else(|| base.join(raw_logo).ok())
            .map(|url| url.to_string())
    };
    Some(PanelInfo { logo })
}

async fn fetch_page_info(http: &Client, site: &str) -> PageInfo {
    let empty = PageInfo {
        icons: Vec::new(),
        looks_like_panel: false,
    };
    let url = format!("{}/", site.trim_end_matches('/'));
    let Ok(response) = http
        .get(url)
        .header(ACCEPT, "text/html,application/xhtml+xml")
        .header(ACCEPT_ENCODING, "gzip")
        .header(USER_AGENT, user_agent())
        .timeout(PAGE_TIMEOUT)
        .send()
        .await
    else {
        return empty;
    };
    if !response.status().is_success() {
        return empty;
    }
    let final_url = response.url().clone();
    let Ok(bytes) = read_limited(response, MAX_PAGE_BYTES).await else {
        return empty;
    };
    let html = String::from_utf8_lossy(&bytes);
    PageInfo {
        icons: extract_icon_links(&html, &final_url),
        looks_like_panel: page_looks_like_panel(&html),
    }
}

/// new-api / one-api pages share the same default icon; if `/api/status`
/// hangs (common on overloaded relays), the title still tells us not to grab
/// the panel's shared favicon.
fn page_looks_like_panel(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    if lower.contains("new-api") || lower.contains("one-api") {
        return true;
    }
    let Some(title_start) = lower.find("<title") else {
        return false;
    };
    let after_open = match lower[title_start..].find('>') {
        Some(offset) => title_start + offset + 1,
        None => return false,
    };
    let Some(title_end) = lower[after_open..].find("</title>") else {
        return false;
    };
    let title = lower[after_open..after_open + title_end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    matches!(title.as_str(), "new api" | "one api")
        || title.starts_with("new api ")
        || title.starts_with("one api ")
}

struct IconLink {
    href: String,
    in_head: bool,
    svg: bool,
    side: i32,
}

fn extract_icon_links(html: &str, base: &Url) -> Vec<String> {
    let cleaned = strip_comments(html);
    let text = cleaned.as_str();
    let lower = text.to_ascii_lowercase();
    let head_end = lower
        .find("</head")
        .or_else(|| lower.find("<body"))
        .unwrap_or(text.len());
    let bytes = text.as_bytes();
    let mut links: Vec<IconLink> = Vec::new();
    let mut cursor = 0usize;

    while let Some(relative) = lower[cursor..].find("<link") {
        let start = cursor + relative;
        let after = start + 5;
        if after < bytes.len()
            && !(bytes[after].is_ascii_whitespace() || bytes[after] == b'>' || bytes[after] == b'/')
        {
            cursor = after;
            continue;
        }
        let Some(end_relative) = text[after..].find('>') else {
            break;
        };
        let end = after + end_relative + 1;
        let tag = &text[start..end];
        cursor = end;

        let attrs = parse_tag_attrs(tag);
        let rel = attrs
            .get("rel")
            .map(|value| value.to_ascii_lowercase())
            .unwrap_or_default();
        let mut is_icon = false;
        let mut is_touch = false;
        for token in rel.split_whitespace() {
            match token {
                "icon" => is_icon = true,
                "apple-touch-icon" | "apple-touch-icon-precomposed" => is_touch = true,
                _ => {}
            }
        }
        if !is_icon && !is_touch {
            continue;
        }
        let raw_href = attrs.get("href").map(|s| s.trim()).unwrap_or("");
        if raw_href.is_empty() {
            continue;
        }
        let raw_href = decode_entities(raw_href);
        let href = if raw_href.starts_with("data:") {
            raw_href
        } else {
            match base.join(&raw_href) {
                Ok(url) => url.to_string(),
                Err(_) => continue,
            }
        };
        let lookup = href
            .split(['?', '#'])
            .next()
            .unwrap_or(&href)
            .to_ascii_lowercase();
        let typ = attrs
            .get("type")
            .map(|value| value.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let svg = typ == "image/svg+xml"
            || lookup.starts_with("data:image/svg+xml")
            || (!lookup.starts_with("data:") && lookup.ends_with(".svg"));
        let mut side = nearest_side(attrs.get("sizes").map(String::as_str).unwrap_or(""));
        if side == 0 && !lookup.starts_with("data:") {
            if let Some(filename) = lookup.rsplit('/').next() {
                if let Some(found) = filename_size(filename) {
                    side = found;
                }
            }
        }
        if side == 0 && is_touch && !is_icon {
            side = 180;
        }
        links.push(IconLink {
            href,
            in_head: start < head_end,
            svg,
            side,
        });
    }

    links.sort_by(|a, b| {
        b.in_head
            .cmp(&a.in_head)
            .then_with(|| b.svg.cmp(&a.svg))
            .then_with(|| (b.side > 0).cmp(&(a.side > 0)))
            .then_with(|| side_rank(a.side).cmp(&side_rank(b.side)))
    });

    let mut out: Vec<String> = Vec::new();
    for link in links {
        if !out.contains(&link.href) {
            out.push(link.href);
        }
    }
    out
}

fn strip_comments(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        if let Some(end) = after.find("-->") {
            rest = &after[end + 3..];
        } else {
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

fn parse_tag_attrs(tag: &str) -> HashMap<String, String> {
    let bytes = tag.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut attrs = HashMap::new();
    // Skip the tag name (`<link`).
    while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
        i += 1;
    }
    while i < len {
        while i < len && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= len || bytes[i] == b'>' {
            break;
        }
        let name_start = i;
        while i < len
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = tag[name_start..i].to_ascii_lowercase();
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < len && bytes[i] == b'=' {
            i += 1;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < len && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let value_start = i;
                while i < len && bytes[i] != quote {
                    i += 1;
                }
                value = tag[value_start..i].to_string();
                if i < len {
                    i += 1;
                }
            } else {
                let value_start = i;
                while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                value = tag[value_start..i].to_string();
            }
        }
        attrs.entry(name).or_insert(value);
    }
    attrs
}

fn decode_entities(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn nearest_side(sizes: &str) -> i32 {
    let bytes = sizes.as_bytes();
    let len = bytes.len();
    let mut best = 0i32;
    let mut i = 0usize;
    while i < len {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let width = sizes[start..i].parse::<i32>().ok();
            if i < len && (bytes[i] == b'x' || bytes[i] == b'X') {
                i += 1;
                let height_start = i;
                while i < len && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if height_start < i {
                    let height = sizes[height_start..i].parse::<i32>().ok();
                    if let (Some(width), Some(height)) = (width, height) {
                        let side = width.max(height);
                        if side > 0 && (best == 0 || side_rank(side) < side_rank(best)) {
                            best = side;
                        }
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    best
}

fn filename_size(filename: &str) -> Option<i32> {
    let stem = filename.rsplit_once('.')?.0;
    let (width, height) = stem.rsplit_once('x')?;
    if width.len() < 2 || width.len() > 4 || width != height {
        return None;
    }
    let side = width.parse::<i32>().ok()?;
    (side > 0).then_some(side)
}

fn side_rank(side: i32) -> i32 {
    if side <= 0 {
        i32::MAX
    } else if side >= 64 {
        side
    } else {
        1_000_000 - side
    }
}

async fn fetch_icon(
    http: &Client,
    candidate: &str,
    allow_private: bool,
) -> Result<ProviderFavicon, String> {
    let candidate = candidate.trim();
    if candidate.is_empty() {
        return Err("空图标地址".into());
    }
    if candidate.starts_with("data:") {
        let bytes = decode_data_uri(candidate).ok_or_else(|| "data URI 无法解码".to_string())?;
        if bytes.is_empty() || bytes.len() > MAX_ICON_BYTES {
            return Err("图标大小无效".into());
        }
        let content_type =
            detect_image_type(&bytes, "").ok_or_else(|| "data URI 不是图片".to_string())?;
        return Ok(ProviderFavicon {
            content_type,
            bytes: Arc::new(bytes),
        });
    }

    let url = Url::parse(candidate).map_err(|_| "图标地址格式无效".to_string())?;
    validate_public_url(&url, allow_private)?;
    let response = http
        .get(url)
        .header(
            ACCEPT,
            "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.5",
        )
        .header(ACCEPT_ENCODING, "gzip")
        .header(USER_AGENT, user_agent())
        .timeout(ICON_TIMEOUT)
        .send()
        .await
        .map_err(|err| err.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    let declared = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let declared_mime = declared
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if declared_mime == "text/html" || declared_mime == "application/json" {
        return Err("响应的内容不是图片".into());
    }
    let bytes = read_limited(response, MAX_ICON_BYTES).await?;
    if bytes.is_empty() {
        return Err("图标内容为空".into());
    }
    let content_type =
        detect_image_type(&bytes, &declared).ok_or_else(|| "响应不是可识别的图片".to_string())?;
    Ok(ProviderFavicon {
        content_type,
        bytes: Arc::new(bytes),
    })
}

async fn read_limited(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, String> {
    let encoding = response
        .headers()
        .get(CONTENT_ENCODING)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(length) = response.content_length() {
        if length > limit as u64 {
            return Err("响应内容过大".into());
        }
    }
    let mut raw = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| format!("读取响应失败：{err}"))?
    {
        if raw.len().saturating_add(chunk.len()) > limit {
            return Err("响应内容过大".into());
        }
        raw.extend_from_slice(&chunk);
    }
    if !encoding.contains("gzip") {
        return Ok(raw);
    }
    let mut decoder = flate2::read::GzDecoder::new(raw.as_slice());
    let mut out = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let read = decoder
            .read(&mut buffer)
            .map_err(|err| format!("解压响应失败：{err}"))?;
        if read == 0 {
            break;
        }
        if out.len().saturating_add(read) > limit {
            return Err("响应内容过大".into());
        }
        out.extend_from_slice(&buffer[..read]);
    }
    Ok(out)
}

fn decode_data_uri(uri: &str) -> Option<Vec<u8>> {
    let rest = uri.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    if meta.to_ascii_lowercase().ends_with(";base64") {
        let cleaned: String = data
            .chars()
            .filter(|ch| !ch.is_ascii_whitespace())
            .collect();
        return B64.decode(cleaned.as_bytes()).ok();
    }
    let bytes = data.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push(high * 16 + low);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    Some(out)
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn detect_image_type(bytes: &[u8], declared: &str) -> Option<String> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("image/png".into());
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg".into());
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif".into());
    }
    if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) || bytes.starts_with(&[0x00, 0x00, 0x02, 0x00])
    {
        return Some("image/x-icon".into());
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp".into());
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" && matches!(&bytes[8..12], b"avif" | b"avis") {
        return Some("image/avif".into());
    }
    let head = &bytes[..bytes.len().min(512)];
    let text = String::from_utf8_lossy(head);
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    let lower = trimmed.to_ascii_lowercase();
    if (lower.starts_with("<svg") || (lower.starts_with("<?xml") && lower.contains("<svg")))
        && !lower.contains("<html")
    {
        return Some("image/svg+xml".into());
    }
    if trimmed.starts_with('<') {
        return None;
    }
    let mime = declared
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        "image/png"
        | "image/jpeg"
        | "image/webp"
        | "image/gif"
        | "image/x-icon"
        | "image/vnd.microsoft.icon"
        | "image/avif"
        | "image/bmp" => Some(mime),
        "image/jpg" => Some("image/jpeg".into()),
        _ => None,
    }
}

fn validate_public_url(url: &Url, allow_private: bool) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("仅支持 http 或 https 地址".into());
    }
    let Some(host) = url.host_str() else {
        return Err("地址缺少网站域名".into());
    };
    if !allow_private && !is_public_host(host) {
        return Err("本地或内网地址无法获取网站图标".into());
    }
    Ok(())
}

fn is_public_host(host: &str) -> bool {
    let normalized = host
        .trim_matches(|ch| ch == '[' || ch == ']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if normalized.is_empty() {
        return false;
    }
    if let Ok(ip) = normalized.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                !(v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    || v4.is_broadcast()
                    || v4.is_documentation()
                    || v4.is_multicast()
                    || v4.is_unspecified()
                    || v4.octets()[0] == 0
                    || (v4.octets()[0] == 100 && (64..=127).contains(&v4.octets()[1]))
                    || (v4.octets()[0] == 198 && (18..=19).contains(&v4.octets()[1])))
            }
            IpAddr::V6(v6) => {
                !(v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || v6.is_unique_local()
                    || v6.is_unicast_link_local())
            }
        };
    }
    normalized != "localhost"
        && !normalized.ends_with(".localhost")
        && !normalized.ends_with(".local")
        && !normalized.ends_with(".internal")
        && !normalized.ends_with(".home.arpa")
        && normalized.contains('.')
}

fn favicon_sites(base: &str, allow_private: bool) -> Result<Vec<String>, String> {
    let url = Url::parse(base.trim()).map_err(|_| "Base URL 格式无效".to_string())?;
    validate_public_url(&url, allow_private)?;
    let host = url
        .host_str()
        .ok_or_else(|| "Base URL 缺少域名".to_string())?;
    let mut sites: Vec<String> = Vec::new();
    let mut push = |site: String| {
        if !sites.contains(&site) {
            sites.push(site);
        }
    };
    let authority = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    };
    if url.scheme() == "http" {
        push(format!("http://{authority}"));
    }
    push(format!("https://{authority}"));

    let normalized = host
        .trim_matches(|ch| ch == '[' || ch == ']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if normalized.parse::<IpAddr>().is_ok() {
        return Ok(sites);
    }
    let labels: Vec<&str> = normalized.split('.').collect();
    if let Some(registrable) = registrable_domain(&labels) {
        let mut current = normalized;
        let mut depth = 0usize;
        while current != registrable && depth < MAX_DOMAIN_DEPTH {
            let Some((_, rest)) = current.split_once('.') else {
                break;
            };
            current = rest.to_string();
            depth += 1;
            if current == registrable || registrable.ends_with(&format!(".{current}")) {
                push(format!("https://{current}"));
            }
        }
    }
    Ok(sites)
}

fn registrable_domain(labels: &[&str]) -> Option<String> {
    const MULTI_SUFFIXES: &[&[&str]] = &[
        &["com", "cn"],
        &["net", "cn"],
        &["org", "cn"],
        &["gov", "cn"],
        &["edu", "cn"],
        &["com", "hk"],
        &["com", "tw"],
        &["co", "jp"],
        &["co", "uk"],
        &["com", "au"],
        &["com", "sg"],
        &["com", "br"],
        &["co", "kr"],
        &["co", "in"],
    ];
    let count = labels.len();
    if count < 2 {
        return None;
    }
    let last_two = [labels[count - 2], labels[count - 1]];
    if count >= 3 && MULTI_SUFFIXES.iter().any(|suffix| *suffix == last_two) {
        return Some(labels[count - 3..].join("."));
    }
    Some(labels[count - 2..].join("."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    #[test]
    fn favicon_sites_walks_up_to_registrable_domain() {
        let sites = favicon_sites("https://api.deepseek.com/v1", false).unwrap();
        assert_eq!(
            sites,
            vec!["https://api.deepseek.com", "https://deepseek.com"]
        );

        let sites = favicon_sites("https://foo.bar.com.cn/v1", false).unwrap();
        assert_eq!(sites, vec!["https://foo.bar.com.cn", "https://bar.com.cn"]);

        let sites = favicon_sites("https://gogo.aiqingxiang.xyz/v1", false).unwrap();
        assert_eq!(
            sites,
            vec!["https://gogo.aiqingxiang.xyz", "https://aiqingxiang.xyz"]
        );
    }

    #[test]
    fn rejects_local_and_private_hosts() {
        assert!(favicon_sites("http://127.0.0.1:3426/v1", false).is_err());
        assert!(favicon_sites("http://localhost:8080/v1", false).is_err());
        assert!(favicon_sites("http://192.168.1.20/v1", false).is_err());
        assert!(favicon_sites("http://[::1]:8080/v1", false).is_err());
        assert!(favicon_sites("not a url", false).is_err());
        assert!(favicon_sites("http://127.0.0.1:8080/v1", true).is_ok());
    }

    #[test]
    fn parses_page_icons_in_preferred_order() {
        let base = Url::parse("https://relay.example.com/v1/chat").unwrap();
        let html = r#"
            <html><head>
              <!-- <link rel="icon" href="/commented.png"> -->
              <link data-base-href="/wrong.png" rel="alternate icon" type="image/png" href="/favicon.png">
              <link rel="apple-touch-icon" href="touch.png">
              <link rel="icon" type="image/svg+xml" href="/icon.svg">
            </head><body>
              <link rel="icon" href="/late-32x32.png" sizes="32x32">
              <link rel="shortcut icon" href="/late-64x64.png" sizes="64x64">
            </body></html>
        "#;
        let links = extract_icon_links(html, &base);
        assert_eq!(links.len(), 5);
        assert_eq!(links[0], "https://relay.example.com/icon.svg");
        assert_eq!(links[1], "https://relay.example.com/v1/touch.png");
        assert_eq!(links[2], "https://relay.example.com/favicon.png");
        assert_eq!(links[3], "https://relay.example.com/late-64x64.png");
        assert_eq!(links[4], "https://relay.example.com/late-32x32.png");
        assert!(!links.iter().any(|href| href.contains("commented")));
    }

    #[test]
    fn parses_new_api_status_logo() {
        let base = Url::parse("https://relay.example.com/").unwrap();
        let body = br#"{"success":true,"data":{"system_name":"Relay","logo":"/logo/relay.png"}}"#;
        let panel = parse_panel_status(body, &base).unwrap();
        assert_eq!(
            panel.logo.as_deref(),
            Some("https://relay.example.com/logo/relay.png")
        );

        let body = br#"{"success":true,"data":{"system_name":null}}"#;
        assert!(parse_panel_status(body, &base).is_none());

        let body = br#"{"success":true,"data":{"logo":"/logo.png"}}"#;
        assert!(parse_panel_status(body, &base).is_none());
    }

    #[test]
    fn detects_default_panel_pages() {
        assert!(page_looks_like_panel(
            "<html><head><title>New API</title></head></html>"
        ));
        assert!(page_looks_like_panel(
            "<html><head><title> One  API </title></head></html>"
        ));
        assert!(page_looks_like_panel(
            "<script src=\"/assets/new-api.js\"></script>"
        ));
        assert!(!page_looks_like_panel(
            "<html><head><title>AgentRouter</title></head></html>"
        ));
        assert!(!page_looks_like_panel(
            "<html><head><title>API Reference</title></head></html>"
        ));
    }

    #[test]
    fn detects_image_payloads_and_data_uris() {
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0];
        assert_eq!(
            detect_image_type(&png, "application/octet-stream").as_deref(),
            Some("image/png")
        );
        assert_eq!(detect_image_type(b"<html></html>", "image/png"), None);
        assert_eq!(
            detect_image_type(b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>", "").as_deref(),
            Some("image/svg+xml")
        );
        assert_eq!(
            detect_image_type(&[0, 0, 1, 0, 1, 0], "application/octet-stream").as_deref(),
            Some("image/x-icon")
        );

        let data = decode_data_uri("data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%3E%3C%2Fsvg%3E").unwrap();
        assert_eq!(
            detect_image_type(&data, "").as_deref(),
            Some("image/svg+xml")
        );

        let base64_png = decode_data_uri("data:image/png;base64,iVBORw0KGgo=").unwrap();
        assert!(base64_png.starts_with(&[0x89, b'P', b'N', b'G']));
    }

    #[tokio::test]
    async fn prefers_new_api_logo_and_caches_it() {
        let logo_hits = Arc::new(AtomicUsize::new(0));
        let hits = Arc::clone(&logo_hits);
        let app = axum::Router::new()
            .route(
                "/api/status",
                axum::routing::get(|| async {
                    axum::Json(serde_json::json!({
                        "success": true,
                        "data": { "system_name": "Relay", "logo": "/custom-logo.png" }
                    }))
                }),
            )
            .route(
                "/custom-logo.png",
                axum::routing::get(move || {
                    let hits = Arc::clone(&hits);
                    async move {
                        hits.fetch_add(1, AtomicOrdering::SeqCst);
                        (
                            [(axum::http::header::CONTENT_TYPE, "image/png")],
                            vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3],
                        )
                    }
                }),
            )
            .route(
                "/favicon.ico",
                axum::routing::get(|| async { (axum::http::StatusCode::OK, "generic") }),
            )
            .route("/", axum::routing::get(|| async { "hello" }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = Client::builder().no_proxy().build().unwrap();

        let (bytes, content_type) = fetch_favicon(
            &client,
            &format!("http://127.0.0.1:{}/v1", addr.port()),
            true,
        )
        .await
        .unwrap();
        assert_eq!(content_type, "image/png");
        assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        assert_eq!(logo_hits.load(AtomicOrdering::SeqCst), 1);

        let dir = tempfile::tempdir().unwrap();
        let mut provider = ProviderConfig {
            id: "relay".into(),
            name: "Relay".into(),
            protocol: agentx_core::Protocol::OpenAi,
            base_url: format!("http://127.0.0.1:{}/v1", addr.port()),
            base_urls: HashMap::new(),
            auth_mode: AuthMode::ApiKey,
            subscription_kind: None,
            api_keys: vec![],
            accounts: vec![],
            models: vec![],
            available_models: vec![],
            model_map: HashMap::new(),
            model_settings: HashMap::new(),
            enabled: true,
            accent: "#6E73F7".into(),
            headers: HashMap::new(),
            extra_body: HashMap::new(),
            client_identity: Default::default(),
        };
        // Cache path uses the normal public-host restriction; use a public URL
        // to exercise cache hits without contacting the network.
        provider.base_url = "https://relay.example.com/v1".into();
        let cached = FaviconCache::new(dir.path().join("cache"));
        let icon = ProviderFavicon {
            content_type: "image/png".into(),
            bytes: Arc::new(vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        };
        cached.memory_store(
            "relay",
            &cache_source(&provider.base_url),
            &icon,
            now_secs(),
        );
        let hit = cached.get(&client, &provider, false).await.unwrap();
        assert_eq!(hit.content_type, "image/png");

        server.abort();
    }
}
