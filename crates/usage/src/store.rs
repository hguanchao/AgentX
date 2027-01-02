use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;

use crate::record::{
    range_start_ms, summarize, summarize_report, RequestDiagnostics, RequestSecurityFilter,
    UsageRange, UsageRecord, UsageRequestsPage, UsageSummary,
};

/// Upper bound for the in-memory usage cache. Larger logs fall back to
/// streaming reads from disk so memory use stays bounded.
const MAX_CACHED_RECORDS: usize = 50_000;
const MAX_CACHED_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// Number of per-request diagnostic files kept in `usage-details/`.
const MAX_DETAIL_FILES: usize = 300;
/// Prune diagnostic files every N writes instead of listing the directory on
/// every single request.
const DETAIL_PRUNE_EVERY: u64 = 20;

#[derive(Debug, Error)]
pub enum UsageError {
    #[error("usage storage I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

fn io_err(path: &Path, source: std::io::Error) -> UsageError {
    UsageError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn valid_detail_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

#[derive(Debug)]
struct UsageCache {
    file_len: u64,
    records: Vec<UsageRecord>,
}

/// Appends JSONL records behind a mutex and serves aggregates from an
/// incremental in-memory cache, avoiding a full file parse on every poll.
#[derive(Debug, Clone)]
pub struct UsageStore {
    path: PathBuf,
    write_lock: Arc<Mutex<()>>,
    cache: Arc<RwLock<Option<UsageCache>>>,
    initialized: Arc<AtomicBool>,
    detail_writes: Arc<AtomicU64>,
}

impl UsageStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            write_lock: Arc::new(Mutex::new(())),
            cache: Arc::new(RwLock::new(None)),
            initialized: Arc::new(AtomicBool::new(false)),
            detail_writes: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Removes all recorded usage rows while keeping the log file in place.
    pub async fn clear(&self) -> Result<(), UsageError> {
        let _guard = self.write_lock.lock().await;
        self.init().await?;
        tokio::fs::write(&self.path, b"")
            .await
            .map_err(|e| io_err(&self.path, e))?;
        *self
            .cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(UsageCache {
            file_len: 0,
            records: Vec::new(),
        });
        let details = self.details_dir();
        if details.exists() {
            let _ = tokio::fs::remove_dir_all(&details).await;
        }
        Ok(())
    }

    fn details_dir(&self) -> PathBuf {
        self.path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("usage-details")
    }

    /// Persists a bounded diagnostics file for one request.
    pub async fn save_detail(
        &self,
        id: &str,
        detail: &RequestDiagnostics,
    ) -> Result<(), UsageError> {
        if !valid_detail_id(id) {
            return Err(UsageError::Io {
                path: self.details_dir(),
                source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid detail id"),
            });
        }
        let dir = self.details_dir();
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| io_err(&dir, e))?;
        let path = dir.join(format!("{id}.json"));
        let bytes = serde_json::to_vec(detail).map_err(|e| {
            io_err(
                &path,
                std::io::Error::new(std::io::ErrorKind::InvalidData, e),
            )
        })?;
        tokio::fs::write(&path, bytes)
            .await
            .map_err(|e| io_err(&path, e))?;
        let writes = self.detail_writes.fetch_add(1, Ordering::Relaxed) + 1;
        if writes == 1 || writes % DETAIL_PRUNE_EVERY == 0 {
            let store = self.clone();
            let dir = dir.clone();
            tokio::spawn(async move {
                store.prune_details(&dir).await;
            });
        }
        Ok(())
    }

    /// Reads back one request's diagnostics, or `None` when it expired/was missing.
    pub async fn get_detail(&self, id: &str) -> Result<Option<RequestDiagnostics>, UsageError> {
        if !valid_detail_id(id) {
            return Ok(None);
        }
        let path = self.details_dir().join(format!("{id}.json"));
        let bytes = match tokio::fs::read(&path).await {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(io_err(&path, err)),
        };
        let detail = serde_json::from_slice(&bytes).map_err(|err| {
            io_err(
                &path,
                std::io::Error::new(std::io::ErrorKind::InvalidData, err),
            )
        })?;
        Ok(Some(detail))
    }

    async fn prune_details(&self, dir: &Path) {
        let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
            return;
        };
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
        while let Ok(Some(entry)) = entries.next_entry().await {
            if !entry.file_name().to_string_lossy().ends_with(".json") {
                continue;
            }
            let modified = entry
                .metadata()
                .await
                .ok()
                .and_then(|meta| meta.modified().ok())
                .unwrap_or(std::time::UNIX_EPOCH);
            files.push((modified, entry.path()));
        }
        if files.len() <= MAX_DETAIL_FILES {
            return;
        }
        files.sort_by_key(|(modified, _)| *modified);
        let remove_count = files.len() - MAX_DETAIL_FILES;
        for (_, path) in files.into_iter().take(remove_count) {
            let _ = tokio::fs::remove_file(path).await;
        }
    }

    pub async fn init(&self) -> Result<(), UsageError> {
        if self.initialized.load(Ordering::Acquire) {
            return Ok(());
        }
        if let Some(parent) = self.path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| io_err(parent, e))?;
        }
        self.initialized.store(true, Ordering::Release);
        Ok(())
    }

    /// Appends one record as a single JSON line.
    pub async fn append(&self, record: &UsageRecord) -> Result<(), UsageError> {
        let _guard = self.write_lock.lock().await;
        self.init().await?;

        let mut line = serde_json::to_vec(record).map_err(|e| {
            io_err(
                &self.path,
                std::io::Error::new(std::io::ErrorKind::InvalidData, e),
            )
        })?;
        line.push(b'\n');

        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .await
            .map_err(|e| io_err(&self.path, e))?;
        file.write_all(&line)
            .await
            .map_err(|e| io_err(&self.path, e))?;
        drop(file);

        let mut cache = self
            .cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(cached) = cache.as_mut() {
            if cached.records.len() >= MAX_CACHED_RECORDS {
                *cache = None;
            } else {
                cached.file_len = cached.file_len.saturating_add(line.len() as u64);
                cached.records.push(record.clone());
            }
        }
        Ok(())
    }

    /// Summarizes records with `timestamp_ms >= since_ms` (all records if None).
    pub async fn summary_since(&self, since_ms: Option<i64>) -> Result<UsageSummary, UsageError> {
        let _guard = self.write_lock.lock().await;
        if self.refresh_cache().await? {
            let cache = self
                .cache
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let records = &cache.as_ref().expect("cache refreshed").records;
            let selected: Vec<UsageRecord> = records
                .iter()
                .filter(|record| since_ms.is_none_or(|from| record.timestamp_ms >= from))
                .cloned()
                .collect();
            return Ok(summarize(&selected));
        }
        let records = self.read_records_from_disk().await?;
        let selected: Vec<UsageRecord> = records
            .into_iter()
            .filter(|record| since_ms.is_none_or(|from| record.timestamp_ms >= from))
            .collect();
        Ok(summarize(&selected))
    }

    /// Builds the range summary plus trend timeline and 53-week heatmap from one read.
    pub async fn report(
        &self,
        range: UsageRange,
        now_ms: i64,
        tz_offset_minutes: i32,
    ) -> Result<UsageSummary, UsageError> {
        let _guard = self.write_lock.lock().await;
        if self.refresh_cache().await? {
            let cache = self
                .cache
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let records = &cache.as_ref().expect("cache refreshed").records;
            return Ok(summarize_report(records, range, now_ms, tz_offset_minutes));
        }
        let records = self.read_records_from_disk().await?;
        Ok(summarize_report(&records, range, now_ms, tz_offset_minutes))
    }

    /// Lists usage records in the selected range, newest first.
    pub async fn requests(
        &self,
        range: UsageRange,
        now_ms: i64,
        tz_offset_minutes: i32,
        limit: usize,
        offset: usize,
        filter: RequestSecurityFilter,
    ) -> Result<UsageRequestsPage, UsageError> {
        let _guard = self.write_lock.lock().await;
        let since = range_start_ms(range, now_ms, tz_offset_minutes);
        if self.refresh_cache().await? {
            let cache = self
                .cache
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let records = &cache.as_ref().expect("cache refreshed").records;
            return Ok(page_from_records(records, since, filter, limit, offset));
        }
        let records = self.read_records_from_disk().await?;
        Ok(page_from_records(&records, since, filter, limit, offset))
    }

    /// Returns true when a valid in-memory cache is available, reloading it
    /// when the log file is new, changed length, or small enough to cache.
    async fn refresh_cache(&self) -> Result<bool, UsageError> {
        let file_len = match tokio::fs::metadata(&self.path).await {
            Ok(meta) => meta.len(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                *self
                    .cache
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(UsageCache {
                    file_len: 0,
                    records: Vec::new(),
                });
                return Ok(true);
            }
            Err(err) => return Err(io_err(&self.path, err)),
        };
        {
            let cache = self
                .cache
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if cache
                .as_ref()
                .is_some_and(|cached| cached.file_len == file_len)
            {
                return Ok(true);
            }
        }
        if file_len > MAX_CACHED_FILE_BYTES {
            *self
                .cache
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
            return Ok(false);
        }
        let records = self.read_records_from_disk().await?;
        if records.len() > MAX_CACHED_RECORDS {
            *self
                .cache
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
            return Ok(false);
        }
        // Re-stat after reading so a concurrent external append is detected on
        // the next call instead of caching a mismatched length.
        let stable_len = tokio::fs::metadata(&self.path)
            .await
            .map(|meta| meta.len())
            .unwrap_or(file_len);
        *self
            .cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(UsageCache {
            file_len: stable_len,
            records,
        });
        Ok(true)
    }

    async fn read_records_from_disk(&self) -> Result<Vec<UsageRecord>, UsageError> {
        let file = match tokio::fs::File::open(&self.path).await {
            Ok(f) => f,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(io_err(&self.path, err)),
        };

        let mut lines = BufReader::new(file).lines();
        let mut out = Vec::new();
        while let Some(line) = lines.next_line().await.map_err(|e| io_err(&self.path, e))? {
            if line.trim().is_empty() {
                continue;
            }
            // Skip a trailing partial line from an unclean shutdown rather
            // than failing the whole query.
            let Ok(record) = serde_json::from_str::<UsageRecord>(&line) else {
                continue;
            };
            out.push(record);
        }
        Ok(out)
    }
}

fn page_from_records(
    records: &[UsageRecord],
    since_ms: Option<i64>,
    filter: RequestSecurityFilter,
    limit: usize,
    offset: usize,
) -> UsageRequestsPage {
    let matching = || {
        records.iter().rev().filter(move |record| {
            since_ms.is_none_or(|from| record.timestamp_ms >= from) && filter.matches(record)
        })
    };
    let total = matching().count() as u64;
    let items = matching().skip(offset).take(limit).cloned().collect();
    UsageRequestsPage { total, items }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::SecurityRecord;

    fn rec(ts: i64, provider: &str, tokens: u64) -> UsageRecord {
        UsageRecord {
            timestamp_ms: ts,
            kind: "chat".into(),
            inbound_protocol: None,
            upstream_protocol: None,
            request_id: None,
            provider_id: provider.into(),
            model: "m".into(),
            upstream_model: "m".into(),
            stream: false,
            status: 200,
            duration_ms: 15,
            prompt_tokens: tokens,
            completion_tokens: 1,
            total_tokens: tokens + 1,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            error: None,
            agent: None,
            account: None,
            reasoning_effort: None,
            first_token_ms: None,
            security: None,
        }
    }

    #[tokio::test]
    async fn appends_and_summarizes_with_time_window() {
        let dir = tempfile::tempdir().unwrap();
        let store = UsageStore::new(dir.path().join("usage.jsonl"));
        store.append(&rec(100, "p1", 10)).await.unwrap();
        store.append(&rec(200, "p1", 20)).await.unwrap();
        store.append(&rec(300, "p2", 5)).await.unwrap();

        let all = store.summary_since(None).await.unwrap();
        assert_eq!(all.total_requests, 3);
        assert_eq!(all.total_tokens, 38);

        let recent = store.summary_since(Some(200)).await.unwrap();
        assert_eq!(recent.total_requests, 2);
        assert_eq!(recent.by_provider.len(), 2);
    }

    #[tokio::test]
    async fn diagnostics_roundtrip_and_clear_removes_details() {
        let dir = tempfile::tempdir().unwrap();
        let store = UsageStore::new(dir.path().join("usage.jsonl"));
        let detail = RequestDiagnostics {
            method: "POST".into(),
            upstream_url: "https://example.test/v1/chat/completions".into(),
            request_body: "{\"model\":\"m\"}".into(),
            response_status: 200,
            response_body: "{\"ok\":true}".into(),
            ..Default::default()
        };
        store.save_detail("101-1", &detail).await.unwrap();
        assert_eq!(
            store.get_detail("101-1").await.unwrap(),
            Some(detail.clone())
        );
        assert_eq!(store.get_detail("../escape").await.unwrap(), None);
        assert!(store.save_detail("bad/id", &detail).await.is_err());
        assert!(dir
            .path()
            .join("usage-details")
            .join("101-1.json")
            .is_file());

        store.clear().await.unwrap();
        assert_eq!(store.get_detail("101-1").await.unwrap(), None);
    }

    #[tokio::test]
    async fn clear_removes_all_records_and_keeps_store_usable() {
        let dir = tempfile::tempdir().unwrap();
        let store = UsageStore::new(dir.path().join("usage.jsonl"));
        store.append(&rec(100, "p1", 10)).await.unwrap();
        store.append(&rec(200, "p1", 20)).await.unwrap();
        store.clear().await.unwrap();
        assert_eq!(store.summary_since(None).await.unwrap().total_requests, 0);
        store.append(&rec(300, "p2", 5)).await.unwrap();
        assert_eq!(store.summary_since(None).await.unwrap().total_requests, 1);
    }

    #[tokio::test]
    async fn requests_are_newest_first_and_paginated() {
        let dir = tempfile::tempdir().unwrap();
        let store = UsageStore::new(dir.path().join("usage.jsonl"));
        for ts in [100, 200, 300] {
            store.append(&rec(ts, "p1", 10)).await.unwrap();
        }
        let now = 400;
        let first = store
            .requests(
                UsageRange::All,
                now,
                0,
                2,
                0,
                RequestSecurityFilter::All,
            )
            .await
            .unwrap();
        assert_eq!(first.total, 3);
        assert_eq!(
            first
                .items
                .iter()
                .map(|item| item.timestamp_ms)
                .collect::<Vec<_>>(),
            vec![300, 200]
        );
        let second = store
            .requests(
                UsageRange::All,
                now,
                0,
                2,
                2,
                RequestSecurityFilter::All,
            )
            .await
            .unwrap();
        assert_eq!(second.total, 3);
        assert_eq!(
            second
                .items
                .iter()
                .map(|item| item.timestamp_ms)
                .collect::<Vec<_>>(),
            vec![100]
        );
    }

    #[tokio::test]
    async fn cache_token_fields_default_to_zero_for_legacy_records() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("usage.jsonl");
        let store = UsageStore::new(&path);
        let legacy = r#"{"timestampMs":100,"providerId":"p1","model":"m","upstreamModel":"m","stream":false,"status":200,"durationMs":15,"promptTokens":100,"completionTokens":10,"totalTokens":110}"#;
        tokio::fs::write(&path, format!("{legacy}\n"))
            .await
            .unwrap();

        let summary = store.summary_since(None).await.unwrap();
        assert_eq!(summary.total_tokens, 110);
        assert_eq!(summary.cache_read_tokens, 0);
        assert_eq!(summary.cache_write_tokens, 0);

        let mut with_cache = rec(200, "p1", 120);
        with_cache.cache_read_tokens = 80;
        with_cache.cache_write_tokens = 20;
        store.append(&with_cache).await.unwrap();
        let summary = store.summary_since(None).await.unwrap();
        assert_eq!(summary.cache_read_tokens, 80);
        assert_eq!(summary.cache_write_tokens, 20);
        let provider = &summary.by_provider[0];
        assert_eq!(provider.cache_read_tokens, 80);
        assert_eq!(provider.cache_write_tokens, 20);
    }

    #[tokio::test]
    async fn cache_refreshes_after_external_file_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("usage.jsonl");
        let store = UsageStore::new(&path);
        store.append(&rec(100, "p1", 10)).await.unwrap();
        assert_eq!(store.summary_since(None).await.unwrap().total_requests, 1);

        let replacement = format!(
            "{}\n{}\n",
            serde_json::to_string(&rec(200, "p1", 20)).unwrap(),
            serde_json::to_string(&rec(300, "p2", 30)).unwrap()
        );
        tokio::fs::write(&path, replacement).await.unwrap();
        let summary = store.summary_since(None).await.unwrap();
        assert_eq!(summary.total_requests, 2);
        assert_eq!(summary.total_tokens, 52);
        let page = store
            .requests(
                UsageRange::All,
                400,
                0,
                10,
                0,
                RequestSecurityFilter::All,
            )
            .await
            .unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.items[0].timestamp_ms, 300);
    }

    #[tokio::test]
    async fn summarizes_and_filters_security_hits() {
        let dir = tempfile::tempdir().unwrap();
        let store = UsageStore::new(dir.path().join("usage.jsonl"));
        let mut masked = rec(100, "p1", 10);
        masked.security = Some(SecurityRecord {
            masked: 2,
            warned: 1,
            blocked: 0,
            hits: Vec::new(),
        });
        let mut blocked = rec(200, "p1", 20);
        blocked.security = Some(SecurityRecord {
            masked: 1,
            warned: 0,
            blocked: 1,
            hits: Vec::new(),
        });
        let mut warned = rec(300, "p1", 30);
        warned.security = Some(SecurityRecord {
            masked: 0,
            warned: 2,
            blocked: 0,
            hits: Vec::new(),
        });
        store.append(&masked).await.unwrap();
        store.append(&blocked).await.unwrap();
        store.append(&warned).await.unwrap();
        store.append(&rec(400, "p1", 40)).await.unwrap();

        let summary = store.summary_since(None).await.unwrap();
        assert_eq!(summary.security_masked, 3);
        assert_eq!(summary.security_warned, 3);
        assert_eq!(summary.security_blocked, 1);

        let hit = store
            .requests(
                UsageRange::All,
                500,
                0,
                10,
                0,
                RequestSecurityFilter::Hit,
            )
            .await
            .unwrap();
        assert_eq!(hit.total, 3);
        assert_eq!(
            hit.items
                .iter()
                .map(|item| item.timestamp_ms)
                .collect::<Vec<_>>(),
            vec![300, 200, 100]
        );
        let masked_only = store
            .requests(
                UsageRange::All,
                500,
                0,
                10,
                0,
                RequestSecurityFilter::Masked,
            )
            .await
            .unwrap();
        assert_eq!(masked_only.total, 2);
        let warned_only = store
            .requests(
                UsageRange::All,
                500,
                0,
                10,
                0,
                RequestSecurityFilter::Warned,
            )
            .await
            .unwrap();
        assert_eq!(warned_only.total, 2);
        let blocked_only = store
            .requests(
                UsageRange::All,
                500,
                0,
                10,
                0,
                RequestSecurityFilter::Blocked,
            )
            .await
            .unwrap();
        assert_eq!(blocked_only.total, 1);
        assert_eq!(blocked_only.items[0].timestamp_ms, 200);
    }
}
