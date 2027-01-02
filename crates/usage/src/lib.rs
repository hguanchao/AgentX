//! Append-only JSONL usage recording and lightweight aggregation.
#![forbid(unsafe_code)]

mod record;
mod store;

pub use record::{
    range_start_ms, summarize_report, HeaderEntry, HeatmapDay, ProviderUsage, RequestDiagnostics,
    RequestSecurityFilter, SecurityHitRecord, SecurityRecord, UsageBucket, UsageRange, UsageRecord,
    UsageRequestsPage, UsageSummary,
};
pub use store::{UsageError, UsageStore};
