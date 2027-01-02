use serde::{Deserialize, Serialize};

/// 安全防护命中记录：只保存类型、动作和次数，不保存原值。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SecurityHitRecord {
    pub kind: String,
    pub action: String,
    pub count: u32,
}

/// 一次请求的安全防护摘要。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SecurityRecord {
    #[serde(default)]
    pub masked: u32,
    #[serde(default)]
    pub warned: u32,
    #[serde(default)]
    pub blocked: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hits: Vec<SecurityHitRecord>,
}

/// One request/response header pair kept for troubleshooting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HeaderEntry {
    pub name: String,
    pub value: String,
}

/// Bounded, redacted request/response diagnostics for one proxied request.
/// Stored separately from the usage log so large previews stay out of the
/// aggregate cache.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RequestDiagnostics {
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub upstream_url: String,
    #[serde(default)]
    pub inbound_headers: Vec<HeaderEntry>,
    #[serde(default)]
    pub upstream_headers: Vec<HeaderEntry>,
    #[serde(default)]
    pub request_body: String,
    #[serde(default)]
    pub request_body_truncated: bool,
    #[serde(default)]
    pub response_status: u16,
    #[serde(default)]
    pub response_headers: Vec<HeaderEntry>,
    #[serde(default)]
    pub response_body: String,
    #[serde(default)]
    pub response_body_truncated: bool,
    #[serde(default)]
    pub stream: bool,
}

pub const HOUR_MS: i64 = 3_600_000;
fn default_usage_kind() -> String {
    "chat".to_string()
}
pub const DAY_MS: i64 = 86_400_000;
/// Number of week columns rendered by the usage heatmap.
const HEATMAP_WEEKS: i64 = 53;
/// Hard safety ceiling for the "all time" daily timeline (about ten years).
const MAX_ALL_TIMELINE_DAYS: i64 = 3_650;

/// One completed upstream attempt (recorded whether it succeeded or failed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageRecord {
    pub timestamp_ms: i64,
    /// Request capability kind: `chat`, `vision`, `image`, `video`, `speech`,
    /// `search`. Older records default to `chat`.
    #[serde(default = "default_usage_kind")]
    pub kind: String,
    /// 调用方入站协议（openai / responses / anthropic / gemini；旧记录为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbound_protocol: Option<String>,
    /// 实际发往上游的协议；与入站协议不同表示发生了自动协议转换（旧记录为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_protocol: Option<String>,
    /// Lookup id for the bounded troubleshooting diagnostics sidecar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub provider_id: String,
    pub model: String,
    pub upstream_model: String,
    pub stream: bool,
    pub status: u16,
    pub duration_ms: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    /// Cached prompt tokens read (subset of `prompt_tokens`).
    #[serde(default)]
    pub cache_read_tokens: u64,
    /// Cache creation/write tokens (subset of `prompt_tokens`).
    #[serde(default)]
    pub cache_write_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// 调用方 Agent（按请求头识别；旧记录为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// 实际使用的订阅账号或密钥标识（旧记录为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// 请求指定的推理强度（旧记录为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// 流式请求首字耗时（毫秒，旧记录或非流式请求为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_token_ms: Option<u64>,
    /// 安全防护命中摘要（旧记录为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security: Option<SecurityRecord>,
}

/// Aggregate usage per provider over a queried window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUsage {
    pub provider_id: String,
    pub requests: u64,
    pub success_requests: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// Sum of durations over successful (2xx) requests.
    pub success_duration_ms: u64,
}

/// One time bucket in the trend line chart (hourly or daily).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageBucket {
    pub start_ms: i64,
    pub requests: u64,
    pub success_requests: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub success_duration_ms: u64,
}

/// One calendar day in the usage heatmap (local date, Monday-first grid).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeatmapDay {
    /// Local calendar date in `YYYY-MM-DD`.
    pub date: String,
    /// Unix milliseconds at local midnight for this day.
    pub timestamp_ms: i64,
    pub requests: u64,
    pub total_tokens: u64,
    /// True for days after "today" in the current week column.
    pub future: bool,
}

/// Query window accepted by `/api/usage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageRange {
    Last24Hours,
    Last7Days,
    Last30Days,
    All,
}

impl UsageRange {
    pub fn parse(value: Option<&str>) -> Self {
        match value.unwrap_or("24h") {
            "7d" => Self::Last7Days,
            "30d" => Self::Last30Days,
            "all" => Self::All,
            _ => Self::Last24Hours,
        }
    }
}

/// Summary returned by `/api/usage`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummary {
    pub total_requests: u64,
    pub success_requests: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// Mean duration in milliseconds over successful (2xx) requests.
    pub avg_duration_ms: u64,
    /// Sum of durations over successful (2xx) requests.
    pub success_duration_ms: u64,
    /// 当前时间范围内脱敏、提醒、拦截的命中次数合计。
    #[serde(default)]
    pub security_masked: u64,
    #[serde(default)]
    pub security_warned: u64,
    #[serde(default)]
    pub security_blocked: u64,
    pub by_provider: Vec<ProviderUsage>,
    /// Trend buckets for the selected range (local-time aligned).
    #[serde(default)]
    pub timeline: Vec<UsageBucket>,
    /// Continuous 53-week daily series starting on a Monday.
    #[serde(default)]
    pub heatmap: Vec<HeatmapDay>,
}

/// 请求列表接口返回的一页记录（按时间倒序）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageRequestsPage {
    /// 当前时间范围内的记录总数。
    pub total: u64,
    pub items: Vec<UsageRecord>,
}

/// 请求列表的安全防护筛选条件。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RequestSecurityFilter {
    #[default]
    All,
    Hit,
    Masked,
    Warned,
    Blocked,
}

impl RequestSecurityFilter {
    pub fn parse(value: Option<&str>) -> Self {
        match value.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
            "hit" => Self::Hit,
            "masked" => Self::Masked,
            "warned" => Self::Warned,
            "blocked" => Self::Blocked,
            _ => Self::All,
        }
    }

    pub(crate) fn matches(self, record: &UsageRecord) -> bool {
        if self == Self::All {
            return true;
        }
        let Some(security) = &record.security else {
            return false;
        };
        match self {
            Self::All => true,
            Self::Hit => security.masked > 0 || security.warned > 0 || security.blocked > 0,
            Self::Masked => security.masked > 0,
            Self::Warned => security.warned > 0,
            Self::Blocked => security.blocked > 0,
        }
    }
}

/// 指定时间范围在本地时区下的起始时间戳（毫秒，Unix 时间轴）。
pub fn range_start_ms(range: UsageRange, now_ms: i64, tz_offset_minutes: i32) -> Option<i64> {
    let tz_ms = i64::from(tz_offset_minutes.clamp(-14 * 60, 14 * 60)) * 60_000;
    window_start_ms(range, now_ms, tz_ms)
}

pub(crate) fn summarize(records: &[UsageRecord]) -> UsageSummary {
    summarize_refs(&records.iter().collect::<Vec<_>>())
}

fn summarize_refs(records: &[&UsageRecord]) -> UsageSummary {
    let mut summary = UsageSummary::default();
    let mut by_provider = std::collections::BTreeMap::<String, ProviderUsage>::new();

    for r in records {
        let success = is_success(r.status);
        summary.total_requests += 1;
        if success {
            summary.success_requests += 1;
            summary.success_duration_ms += r.duration_ms;
        }
        summary.prompt_tokens += r.prompt_tokens;
        summary.completion_tokens += r.completion_tokens;
        summary.total_tokens += r.total_tokens;
        summary.cache_read_tokens += r.cache_read_tokens;
        summary.cache_write_tokens += r.cache_write_tokens;
        if let Some(security) = &r.security {
            summary.security_masked += u64::from(security.masked);
            summary.security_warned += u64::from(security.warned);
            summary.security_blocked += u64::from(security.blocked);
        }

        let entry = by_provider
            .entry(r.provider_id.clone())
            .or_insert_with(|| ProviderUsage {
                provider_id: r.provider_id.clone(),
                ..ProviderUsage::default()
            });
        entry.requests += 1;
        if success {
            entry.success_requests += 1;
            entry.success_duration_ms += r.duration_ms;
        }
        entry.prompt_tokens += r.prompt_tokens;
        entry.completion_tokens += r.completion_tokens;
        entry.total_tokens += r.total_tokens;
        entry.cache_read_tokens += r.cache_read_tokens;
        entry.cache_write_tokens += r.cache_write_tokens;
    }

    summary.by_provider = by_provider.into_values().collect();
    summary.avg_duration_ms = summary
        .success_duration_ms
        .checked_div(summary.success_requests)
        .unwrap_or(0);
    summary
}

/// Builds the full usage payload: range summary, trend buckets and 53-week heatmap.
pub fn summarize_report(
    records: &[UsageRecord],
    range: UsageRange,
    now_ms: i64,
    tz_offset_minutes: i32,
) -> UsageSummary {
    let tz_ms = i64::from(tz_offset_minutes.clamp(-14 * 60, 14 * 60)) * 60_000;
    let since = window_start_ms(range, now_ms, tz_ms);
    let selected: Vec<&UsageRecord> = records
        .iter()
        .filter(|record| since.is_none_or(|from| record.timestamp_ms >= from))
        .collect();

    let mut summary = summarize_refs(&selected);
    summary.timeline = build_timeline(&selected, range, now_ms, tz_ms);
    summary.heatmap = build_heatmap(records, now_ms, tz_ms);
    summary
}

fn is_success(status: u16) -> bool {
    (200..300).contains(&status)
}

fn window_start_ms(range: UsageRange, now_ms: i64, tz_ms: i64) -> Option<i64> {
    let now_local = now_ms + tz_ms;
    match range {
        UsageRange::Last24Hours => {
            let current_hour = now_local.div_euclid(HOUR_MS) * HOUR_MS;
            Some(current_hour - 23 * HOUR_MS - tz_ms)
        }
        UsageRange::Last7Days | UsageRange::Last30Days => {
            let days = if range == UsageRange::Last7Days {
                7
            } else {
                30
            };
            let today = now_local.div_euclid(DAY_MS);
            Some((today - (days - 1)) * DAY_MS - tz_ms)
        }
        UsageRange::All => None,
    }
}

fn build_timeline(
    records: &[&UsageRecord],
    range: UsageRange,
    now_ms: i64,
    tz_ms: i64,
) -> Vec<UsageBucket> {
    let now_local = now_ms + tz_ms;
    let today = now_local.div_euclid(DAY_MS);
    let (step, start_local, count) = match range {
        UsageRange::Last24Hours => {
            let current_hour = now_local.div_euclid(HOUR_MS) * HOUR_MS;
            (HOUR_MS, current_hour - 23 * HOUR_MS, 24usize)
        }
        UsageRange::Last7Days => (DAY_MS, (today - 6) * DAY_MS, 7usize),
        UsageRange::Last30Days => (DAY_MS, (today - 29) * DAY_MS, 30usize),
        UsageRange::All => {
            let earliest = records
                .iter()
                .map(|record| (record.timestamp_ms + tz_ms).div_euclid(DAY_MS))
                .min()
                .unwrap_or(today)
                .min(today);
            let start_day = earliest.max(today - (MAX_ALL_TIMELINE_DAYS - 1));
            let count = usize::try_from(today - start_day + 1).unwrap_or(1).max(1);
            (DAY_MS, start_day * DAY_MS, count)
        }
    };

    let mut buckets: Vec<UsageBucket> = (0..count)
        .map(|index| UsageBucket {
            start_ms: start_local + index as i64 * step - tz_ms,
            ..UsageBucket::default()
        })
        .collect();

    for record in records {
        let local = record.timestamp_ms + tz_ms;
        let bucket_local = if step == HOUR_MS {
            local.div_euclid(HOUR_MS) * HOUR_MS
        } else {
            local.div_euclid(DAY_MS) * DAY_MS
        };
        let index = (bucket_local - start_local) / step;
        if index < 0 {
            continue;
        }
        let Some(bucket) = buckets.get_mut(index as usize) else {
            continue;
        };
        bucket.requests += 1;
        if is_success(record.status) {
            bucket.success_requests += 1;
            bucket.success_duration_ms += record.duration_ms;
        }
        bucket.prompt_tokens += record.prompt_tokens;
        bucket.completion_tokens += record.completion_tokens;
        bucket.total_tokens += record.total_tokens;
        bucket.cache_read_tokens += record.cache_read_tokens;
        bucket.cache_write_tokens += record.cache_write_tokens;
    }
    buckets
}

fn build_heatmap(records: &[UsageRecord], now_ms: i64, tz_ms: i64) -> Vec<HeatmapDay> {
    let today = (now_ms + tz_ms).div_euclid(DAY_MS);
    let weekday_monday0 = (today + 3).rem_euclid(7);
    let current_monday = today - weekday_monday0;
    let start_day = current_monday - (HEATMAP_WEEKS - 1) * 7;
    let total_days = usize::try_from(HEATMAP_WEEKS * 7).unwrap_or(371);

    let mut days: Vec<HeatmapDay> = (0..total_days)
        .map(|offset| {
            let day = start_day + offset as i64;
            let (year, month, date) = civil_from_days(day);
            HeatmapDay {
                date: format!("{year:04}-{month:02}-{date:02}"),
                timestamp_ms: day * DAY_MS - tz_ms,
                requests: 0,
                total_tokens: 0,
                future: day > today,
            }
        })
        .collect();

    for record in records {
        let local = record.timestamp_ms + tz_ms;
        let day = local.div_euclid(DAY_MS);
        if day > today {
            continue;
        }
        let offset = day - start_day;
        if offset < 0 {
            continue;
        }
        let Some(entry) = days.get_mut(offset as usize) else {
            continue;
        };
        entry.requests += 1;
        entry.total_tokens += record.total_tokens;
    }
    days
}

/// Converts days since the Unix epoch to a proleptic Gregorian `(year, month, day)`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TZ_CN_MS: i64 = 8 * HOUR_MS;
    const TZ_OFFSET_MINUTES: i32 = 8 * 60;
    /// 2026-12-30 12:30 local (Asia/Shanghai), a Wednesday.
    const NOW_DAY: i64 = 20_817;
    const NOW_LOCAL_MS: i64 = NOW_DAY * DAY_MS + 12 * HOUR_MS + 30 * 60_000;

    fn local_ms(day: i64, hour: i64, minute: i64) -> i64 {
        day * DAY_MS + hour * HOUR_MS + minute * 60_000 - TZ_CN_MS
    }

    fn record(ts: i64, provider: &str, status: u16, duration_ms: u64) -> UsageRecord {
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
            status,
            duration_ms,
            prompt_tokens: 100,
            completion_tokens: 20,
            total_tokens: 120,
            cache_read_tokens: 30,
            cache_write_tokens: 10,
            error: None,
            agent: None,
            account: None,
            reasoning_effort: None,
            first_token_ms: None,
            security: None,
        }
    }

    #[test]
    fn civil_dates_match_known_days() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(civil_from_days(NOW_DAY), (2026, 12, 30));
    }

    #[test]
    fn hourly_timeline_aligns_to_local_hours_and_counts_successes() {
        let now_ms = NOW_LOCAL_MS - TZ_CN_MS;
        let records = vec![
            // First bucket: yesterday 13:00 local.
            record(local_ms(NOW_DAY - 1, 13, 5), "p1", 200, 1000),
            // Current hour bucket: today 12:10 local.
            record(local_ms(NOW_DAY, 12, 10), "p1", 200, 2000),
            record(local_ms(NOW_DAY, 12, 20), "p2", 502, 500),
        ];
        let report = summarize_report(&records, UsageRange::Last24Hours, now_ms, TZ_OFFSET_MINUTES);

        assert_eq!(report.timeline.len(), 24);
        assert_eq!(report.total_requests, 3);
        assert_eq!(report.success_requests, 2);
        assert_eq!(report.success_duration_ms, 3000);
        assert_eq!(report.avg_duration_ms, 1500);

        let first = &report.timeline[0];
        assert_eq!(first.start_ms, local_ms(NOW_DAY - 1, 13, 0));
        assert_eq!(first.requests, 1);
        assert_eq!(first.success_duration_ms, 1000);

        let last = report.timeline.last().unwrap();
        assert_eq!(last.start_ms, local_ms(NOW_DAY, 12, 0));
        assert_eq!(last.requests, 2);
        assert_eq!(last.success_requests, 1);
        assert_eq!(last.prompt_tokens, 200);
        assert_eq!(last.total_tokens, 240);
        assert_eq!(last.cache_read_tokens, 60);

        let p1 = report
            .by_provider
            .iter()
            .find(|item| item.provider_id == "p1")
            .unwrap();
        assert_eq!(p1.success_requests, 2);
        assert_eq!(p1.success_duration_ms, 3000);
    }

    #[test]
    fn daily_timeline_keeps_local_midnight_boundaries() {
        let now_ms = NOW_LOCAL_MS - TZ_CN_MS;
        // 00:30 local belongs to today's local day even though UTC is still yesterday.
        let records = vec![record(local_ms(NOW_DAY, 0, 30), "p1", 200, 800)];
        let report = summarize_report(&records, UsageRange::Last7Days, now_ms, TZ_OFFSET_MINUTES);

        assert_eq!(report.timeline.len(), 7);
        let last = report.timeline.last().unwrap();
        assert_eq!(last.start_ms, local_ms(NOW_DAY, 0, 0));
        assert_eq!(last.requests, 1);

        let thirty = summarize_report(&records, UsageRange::Last30Days, now_ms, TZ_OFFSET_MINUTES);
        assert_eq!(thirty.timeline.len(), 30);
        assert_eq!(thirty.timeline.last().unwrap().requests, 1);
    }

    #[test]
    fn heatmap_covers_53_monday_first_weeks_and_marks_future_days() {
        let now_ms = NOW_LOCAL_MS - TZ_CN_MS;
        let records = vec![
            record(local_ms(NOW_DAY, 9, 0), "p1", 200, 500),
            record(local_ms(NOW_DAY - 1, 23, 50), "p1", 200, 500),
            // Outside the 53-week window.
            record(local_ms(NOW_DAY - 400, 12, 0), "p1", 200, 500),
        ];
        let report = summarize_report(&records, UsageRange::All, now_ms, TZ_OFFSET_MINUTES);

        assert_eq!(report.heatmap.len(), 371);
        assert_eq!(report.heatmap.first().unwrap().date, "2025-12-29");
        assert_eq!(report.heatmap.last().unwrap().date, "2027-01-03");
        assert!(report.heatmap.last().unwrap().future);

        let today = report
            .heatmap
            .iter()
            .find(|day| day.date == "2026-12-30")
            .unwrap();
        assert_eq!(today.requests, 1);
        assert_eq!(today.total_tokens, 120);
        assert!(!today.future);

        let yesterday = report
            .heatmap
            .iter()
            .find(|day| day.date == "2026-12-29")
            .unwrap();
        assert_eq!(yesterday.requests, 1);

        // 2027-01-01 is a future day and has no traffic.
        let future = report
            .heatmap
            .iter()
            .find(|day| day.date == "2027-01-01")
            .unwrap();
        assert!(future.future);
        assert_eq!(future.requests, 0);
    }

    #[test]
    fn all_time_timeline_spans_from_earliest_daily_bucket() {
        let now_ms = NOW_LOCAL_MS - TZ_CN_MS;
        let records = vec![
            record(local_ms(NOW_DAY - 2, 8, 0), "p1", 200, 400),
            record(local_ms(NOW_DAY, 8, 0), "p1", 400, 400),
        ];
        let report = summarize_report(&records, UsageRange::All, now_ms, TZ_OFFSET_MINUTES);
        assert_eq!(report.timeline.len(), 3);
        assert_eq!(report.timeline[0].requests, 1);
        assert_eq!(report.timeline[2].requests, 1);
        assert_eq!(report.total_requests, 2);
        assert_eq!(report.success_requests, 1);
    }
}
