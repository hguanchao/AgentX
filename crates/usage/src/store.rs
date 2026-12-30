use std::path::{Path, PathBuf};
use std::sync::Arc;

use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;

use crate::record::{summarize, summarize_report, UsageRange, UsageRecord, UsageSummary};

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

/// Appends JSONL records behind a mutex and computes aggregates on demand.
#[derive(Debug, Clone)]
pub struct UsageStore {
    path: PathBuf,
    write_lock: Arc<Mutex<()>>,
}

impl UsageStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            write_lock: Arc::new(Mutex::new(())),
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
            .map_err(|e| io_err(&self.path, e))
    }

    pub async fn init(&self) -> Result<(), UsageError> {
        if let Some(parent) = self.path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| io_err(parent, e))?;
        }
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
        Ok(())
    }

    /// Summarizes records with `timestamp_ms >= since_ms` (all records if None).
    pub async fn summary_since(&self, since_ms: Option<i64>) -> Result<UsageSummary, UsageError> {
        let _guard = self.write_lock.lock().await;
        let records = self.read_matching(since_ms).await?;
        Ok(summarize(&records))
    }

    /// Builds the range summary plus trend timeline and 53-week heatmap from one read.
    pub async fn report(
        &self,
        range: UsageRange,
        now_ms: i64,
        tz_offset_minutes: i32,
    ) -> Result<UsageSummary, UsageError> {
        let _guard = self.write_lock.lock().await;
        let records = self.read_matching(None).await?;
        Ok(summarize_report(&records, range, now_ms, tz_offset_minutes))
    }

    async fn read_matching(&self, since_ms: Option<i64>) -> Result<Vec<UsageRecord>, UsageError> {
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
            if since_ms.is_none_or(|from| record.timestamp_ms >= from) {
                out.push(record);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(ts: i64, provider: &str, tokens: u64) -> UsageRecord {
        UsageRecord {
            timestamp_ms: ts,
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
}
