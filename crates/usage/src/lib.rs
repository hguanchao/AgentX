//! Append-only JSONL usage recording and lightweight aggregation.
#![forbid(unsafe_code)]

mod record;
mod store;

pub use record::{
    range_start_ms, summarize_report, HeatmapDay, ProviderUsage, SecurityHitRecord, SecurityRecord,
    UsageBucket, UsageRange, UsageRecord, UsageRequestsPage, UsageSummary,
};
pub use store::{UsageError, UsageStore};
