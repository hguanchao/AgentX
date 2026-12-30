//! Append-only JSONL usage recording and lightweight aggregation.
#![forbid(unsafe_code)]

mod record;
mod store;

pub use record::{
    summarize_report, HeatmapDay, ProviderUsage, UsageBucket, UsageRange, UsageRecord, UsageSummary,
};
pub use store::{UsageError, UsageStore};
