//! 订阅账号的配额感知排序。
//!
//! 账号的 `AccountQuota` 是最近一次读取的额度快照：窗口已过重置时间的读数
//! 视为过期，不参与比较；仍有生效窗口用尽的账号排到未用尽账号之后，作为最后
//! 兜底；其余账号按最高水位升序排列，让更空闲的账号先承接请求。没有任何配额
//! 读数的账号按中性水位处理，保持原有轮询顺序。

use std::cmp::Ordering;

use agentx_auth::AccountQuota;

/// 没有配额读数时使用的中性水位（百分比）。
const UNKNOWN_PRESSURE: f64 = 50.0;

fn window_in_effect(resets_at_ms: Option<i64>, now_ms: i64) -> bool {
    resets_at_ms.is_none_or(|reset| reset > now_ms)
}

/// 账号当前压力：仍生效窗口中最大的已用百分比；没有可用读数返回 `None`。
pub(crate) fn quota_pressure(quota: Option<&AccountQuota>, now_ms: i64) -> Option<f64> {
    let quota = quota?;
    let mut peak: Option<f64> = None;
    for window in &quota.windows {
        if !window_in_effect(window.resets_at_ms, now_ms) {
            continue;
        }
        let used = if window.used_percent.is_finite() {
            window.used_percent.clamp(0.0, 100.0)
        } else {
            continue;
        };
        peak = Some(peak.map_or(used, |prev| prev.max(used)));
    }
    peak
}

/// 是否有仍生效的窗口已用尽。
pub(crate) fn quota_exhausted(quota: Option<&AccountQuota>, now_ms: i64) -> bool {
    quota_pressure(quota, now_ms).is_some_and(|pressure| pressure >= 99.999)
}

/// 在轮询起点给定的候选索引上叠加配额感知排序。
///
/// `rotated` 是已经按轮询起点旋转并剔除冷却账号后的索引顺序；`quotas` 与账号
/// 原下标对齐。首选账号（会话亲和）未用尽时保持第一，其余账号按压力升序稳定
/// 排序，用尽的账号统一后置。
pub(crate) fn order_account_indices(
    rotated: &[usize],
    preferred: Option<usize>,
    quotas: &[Option<&AccountQuota>],
    now_ms: i64,
) -> Vec<usize> {
    let quota_of = |index: usize| quotas.get(index).copied().flatten();
    let exhausted = |index: usize| quota_exhausted(quota_of(index), now_ms);
    let pressure = |index: usize| {
        quota_pressure(quota_of(index), now_ms).unwrap_or(UNKNOWN_PRESSURE)
    };
    let compare = |a: usize, b: usize| -> Ordering {
        pressure(a)
            .partial_cmp(&pressure(b))
            .unwrap_or(Ordering::Equal)
    };

    let mut primary: Vec<usize> = rotated
        .iter()
        .copied()
        .filter(|&index| !exhausted(index))
        .collect();
    let mut fallback: Vec<usize> = rotated
        .iter()
        .copied()
        .filter(|&index| exhausted(index))
        .collect();
    primary.sort_by(|&a, &b| compare(a, b));
    fallback.sort_by(|&a, &b| compare(a, b));
    if let Some(preferred) = preferred {
        if let Some(position) = primary.iter().position(|&index| index == preferred) {
            let item = primary.remove(position);
            primary.insert(0, item);
        }
    }
    primary.extend(fallback);
    primary
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentx_auth::QuotaWindow;

    fn quota(windows: &[(f64, Option<i64>)]) -> AccountQuota {
        AccountQuota {
            fetched_at_ms: 1_000,
            windows: windows
                .iter()
                .enumerate()
                .map(|(i, (used, reset))| QuotaWindow {
                    id: format!("w{i}"),
                    label: "5 小时".into(),
                    used_percent: *used,
                    resets_at_ms: *reset,
                })
                .collect(),
            plan: None,
            credits_balance: None,
        }
    }

    #[test]
    fn pressure_uses_highest_window_still_in_effect() {
        let now = 10_000;
        let q = quota(&[(20.0, Some(now + 1_000)), (75.0, None)]);
        assert_eq!(quota_pressure(Some(&q), now), Some(75.0));
        assert!(!quota_exhausted(Some(&q), now));

        let expired = quota(&[(100.0, Some(now - 1))]);
        assert_eq!(quota_pressure(Some(&expired), now), None);
        assert!(!quota_exhausted(Some(&expired), now));

        let full = quota(&[(100.0, Some(now + 60_000))]);
        assert!(quota_exhausted(Some(&full), now));

        assert_eq!(quota_pressure(None, now), None);
    }

    #[test]
    fn ordering_prefers_lower_pressure_and_moves_exhausted_last() {
        let now = 10_000;
        let low = quota(&[(10.0, None)]);
        let mid = quota(&[(60.0, Some(now + 60_000))]);
        let spent = quota(&[(100.0, Some(now + 60_000))]);
        let quotas = vec![
            Some(&mid),
            Some(&spent),
            Some(&low),
            None,
        ];
        // 轮询起点从下标 0 开始：mid(60) / spent(100) / low(10) / unknown(中性 50)
        let order = order_account_indices(&[0, 1, 2, 3], None, &quotas, now);
        assert_eq!(order, vec![2, 3, 0, 1]);
    }

    #[test]
    fn preferred_account_stays_first_unless_exhausted_or_resting() {
        let now = 10_000;
        let high = quota(&[(80.0, None)]);
        let low = quota(&[(5.0, None)]);
        let spent = quota(&[(100.0, None)]);
        let quotas = vec![Some(&high), Some(&low), Some(&spent)];

        // 首选账号有可用额度：即使水位更高也保持第一，避免破坏缓存亲和。
        let order = order_account_indices(&[0, 1, 2], Some(0), &quotas, now);
        assert_eq!(order, vec![0, 1, 2]);

        // 首选账号已用尽：不再置顶，排在未用尽账号之后。
        let order = order_account_indices(&[0, 1, 2], Some(2), &quotas, now);
        assert_eq!(order, vec![1, 0, 2]);

        // 首选账号处于冷却期（已不在 rotated 中）时被忽略。
        let order = order_account_indices(&[0, 1], Some(2), &quotas, now);
        assert_eq!(order, vec![1, 0]);
    }
}
