//! Short-lived credential health tracking ("resting") for API keys and
//! subscription accounts. Mirrors Magpie's resting semantics in a lightweight
//! form: failed credentials cool down based on failure class and Retry-After /
//! rate-limit reset hints, and recover immediately after a successful request.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use agentx_usage::HeaderEntry;

use crate::upstream::UpstreamFailure;

const AUTH_REST: Duration = Duration::from_secs(300);
const SERVER_REST: Duration = Duration::from_secs(15);
const TRANSPORT_REST: Duration = Duration::from_secs(10);
const TRANSPORT_TIMEOUT_REST: Duration = Duration::from_secs(30);
const RATE_LIMIT_DEFAULT_REST: Duration = Duration::from_secs(60);
const RATE_LIMIT_MAX_REST: Duration = Duration::from_secs(3600);

#[derive(Default)]
pub(crate) struct RestingStore {
    entries: HashMap<String, Instant>,
}

impl RestingStore {
    pub(crate) fn is_resting(&mut self, id: &str, now: Instant) -> bool {
        match self.entries.get(id).copied() {
            Some(until) if until > now => true,
            Some(_) => {
                self.entries.remove(id);
                false
            }
            None => false,
        }
    }

    pub(crate) fn rest(&mut self, id: String, until: Instant) {
        // Opportunistically drop expired entries so the map does not grow
        // without bound during long-running sessions.
        if self.entries.len() > 256 {
            let now = Instant::now();
            self.entries.retain(|_, until| *until > now);
        }
        let merged = self
            .entries
            .get(&id)
            .copied()
            .map_or(until, |prev| prev.max(until));
        self.entries.insert(id, merged);
    }

    pub(crate) fn clear(&mut self, id: &str) {
        self.entries.remove(id);
    }
}

pub(crate) fn key_rest_id(provider_id: &str, key: &str) -> String {
    format!(
        "key:{provider_id}:{}",
        crate::affinity::key_fingerprint(key)
    )
}

pub(crate) fn account_rest_id(provider_id: &str, account_id: &str) -> String {
    format!("account:{provider_id}:{account_id}")
}

/// How long a credential should rest after this failure, or `None` when the
/// failure is about the request rather than the credential's health.
pub(crate) fn rest_duration(failure: &UpstreamFailure) -> Option<Duration> {
    match failure {
        UpstreamFailure::Transport { timeout, .. } => Some(if *timeout {
            TRANSPORT_TIMEOUT_REST
        } else {
            TRANSPORT_REST
        }),
        UpstreamFailure::Http {
            status,
            forward_headers,
            ..
        } => match status.as_u16() {
            401 | 403 => Some(AUTH_REST),
            408 | 409 | 425 => Some(SERVER_REST),
            429 => Some(rate_limit_rest(forward_headers)),
            500..=599 => Some(SERVER_REST),
            _ => None,
        },
    }
}

fn rate_limit_rest(headers: &[HeaderEntry]) -> Duration {
    let mut best: Option<Duration> = None;
    for entry in headers {
        let name = entry.name.to_ascii_lowercase();
        let is_reset_hint = name == "retry-after"
            || name.starts_with("x-ratelimit-reset")
            || name.starts_with("anthropic-ratelimit-") && name.ends_with("-reset");
        if !is_reset_hint {
            continue;
        }
        if let Some(wait) = parse_retry_wait(&entry.value) {
            let capped = wait.min(RATE_LIMIT_MAX_REST);
            best = Some(best.map_or(capped, |prev| prev.max(capped)));
        }
    }
    best.unwrap_or(RATE_LIMIT_DEFAULT_REST)
}

fn parse_retry_wait(raw: &str) -> Option<Duration> {
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs_f64())
        .unwrap_or(0.0);
    parse_retry_wait_at(raw, now_secs)
}

fn parse_retry_wait_at(raw: &str, now_secs: f64) -> Option<Duration> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    if let Ok(seconds) = value.parse::<f64>() {
        if !seconds.is_finite() || seconds < 0.0 {
            return None;
        }
        // Some providers send absolute reset timestamps instead of a relative
        // delay: accept Unix seconds or milliseconds and clamp past times to 0.
        if seconds >= 100_000_000_000.0 {
            return Some(Duration::from_secs_f64((seconds / 1000.0 - now_secs).max(0.0)));
        }
        if seconds >= 1_000_000_000.0 {
            return Some(Duration::from_secs_f64((seconds - now_secs).max(0.0)));
        }
        return Some(Duration::from_secs_f64(seconds));
    }
    // Common reset header formats: "6m0s", "1h2m3s", "250ms", "1.5s".
    let mut total = 0.0_f64;
    let mut consumed = 0usize;
    let bytes = value.as_bytes();
    while consumed < bytes.len() {
        let start = consumed;
        while consumed < bytes.len()
            && (bytes[consumed].is_ascii_digit() || bytes[consumed] == b'.')
        {
            consumed += 1;
        }
        if start == consumed {
            return None;
        }
        let number: f64 = value[start..consumed].parse().ok()?;
        let unit_start = consumed;
        while consumed < bytes.len() && bytes[consumed].is_ascii_alphabetic() {
            consumed += 1;
        }
        let unit = &value[unit_start..consumed];
        let multiplier = match unit {
            "ms" => 0.001,
            "" | "s" => 1.0,
            "m" => 60.0,
            "h" => 3600.0,
            _ => return None,
        };
        total += number * multiplier;
    }
    if total.is_finite() && total >= 0.0 {
        Some(Duration::from_secs_f64(total))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_retry_after_values_and_duration_hints() {
        assert_eq!(parse_retry_wait("7"), Some(Duration::from_secs(7)));
        assert_eq!(parse_retry_wait("6m0s"), Some(Duration::from_secs(360)));
        assert_eq!(parse_retry_wait("1.5s"), Some(Duration::from_millis(1500)));
        assert_eq!(parse_retry_wait("250ms"), Some(Duration::from_millis(250)));
        assert_eq!(parse_retry_wait("bogus"), None);
        // Absolute reset timestamps are converted relative to now.
        let now = 1_800_000_000.0;
        assert_eq!(
            parse_retry_wait_at("1800000120", now),
            Some(Duration::from_secs(120))
        );
        assert_eq!(
            parse_retry_wait_at("1800000120000", now),
            Some(Duration::from_secs(120))
        );
        assert_eq!(
            parse_retry_wait_at("1799999900", now),
            Some(Duration::from_secs(0))
        );
        assert_eq!(parse_retry_wait_at("120", now), Some(Duration::from_secs(120)));
    }

    #[test]
    fn rate_limit_rest_uses_max_reset_hint_capped() {
        let headers = vec![
            HeaderEntry {
                name: "retry-after".into(),
                value: "7".into(),
            },
            HeaderEntry {
                name: "x-ratelimit-reset-requests".into(),
                value: "6m0s".into(),
            },
            HeaderEntry {
                name: "retry-after".into(),
                value: "99999".into(),
            },
        ];
        assert_eq!(rate_limit_rest(&headers), RATE_LIMIT_MAX_REST);
        assert_eq!(rate_limit_rest(&headers[..2]), Duration::from_secs(360));
        assert_eq!(rate_limit_rest(&[]), RATE_LIMIT_DEFAULT_REST);
    }
}
