use crate::analytics::models::{
    AnalyticsQuery, AnalyticsRange, PaymentAuditQuery, MAX_ANALYTICS_LOOKBACK_MS,
};
use crate::analytics::service::now_ms;

const MINUTE_MS: i64 = 60 * 1000;
const FIFTEEN_MINUTES_MS: i64 = 15 * MINUTE_MS;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const TWELVE_HOURS_MS: i64 = 12 * HOUR_MS;
const DAY_MS: i64 = 24 * HOUR_MS;
const WEEK_MS: i64 = 7 * DAY_MS;
pub const PAYMENT_AUDIT_SUMMARY_BUCKET_MS: i64 = 15 * MINUTE_MS;
const OVER_FIFTEEN_MINUTES_MS: i64 = FIFTEEN_MINUTES_MS + 1;
const OVER_HOUR_MS: i64 = HOUR_MS + 1;
const OVER_TWELVE_HOURS_MS: i64 = TWELVE_HOURS_MS + 1;
const OVER_DAY_MS: i64 = DAY_MS + 1;

/// The `(start_ms, end_ms)` a query covers: its own start and end when they form a valid window,
/// otherwise the `range` ending at `end_ms`. The end is never past now, and the window never longer
/// than `max_window_ms`.
pub fn window_bounds(
    start_ms: Option<i64>,
    end_ms: Option<i64>,
    range: &AnalyticsRange,
    max_window_ms: i64,
) -> (i64, i64) {
    let now = now_ms();
    let end_ms = end_ms.unwrap_or(now).min(now);
    let min_start_ms = end_ms.saturating_sub(max_window_ms);
    let start_ms = start_ms
        .filter(|start_ms| *start_ms >= 0 && *start_ms < end_ms)
        .unwrap_or_else(|| end_ms.saturating_sub(range.window_ms()))
        .max(min_start_ms);
    (start_ms, end_ms)
}

pub fn effective_window_bounds(query: &AnalyticsQuery) -> (i64, i64) {
    window_bounds(
        query.start_ms,
        query.end_ms,
        &query.range,
        MAX_ANALYTICS_LOOKBACK_MS,
    )
}

pub fn effective_payment_audit_window_bounds(query: &PaymentAuditQuery) -> (i64, i64) {
    window_bounds(
        query.start_ms,
        query.end_ms,
        &query.range,
        MAX_ANALYTICS_LOOKBACK_MS,
    )
}

fn bucket_start_expr(query: &AnalyticsQuery, start_ms: i64, end_ms: i64) -> &'static str {
    if query.start_ms.is_some() && query.end_ms.is_some() {
        return match end_ms.saturating_sub(start_ms) {
            0..=FIFTEEN_MINUTES_MS => "toStartOfMinute(created_at)",
            OVER_FIFTEEN_MINUTES_MS..=HOUR_MS => "toStartOfFiveMinutes(created_at)",
            OVER_HOUR_MS..=TWELVE_HOURS_MS => "toStartOfHour(created_at)",
            OVER_TWELVE_HOURS_MS..=DAY_MS => "toStartOfHour(created_at)",
            OVER_DAY_MS..=WEEK_MS => "toStartOfDay(created_at)",
            _ => "toStartOfDay(created_at)",
        };
    }

    match query.range {
        AnalyticsRange::M15 => "toStartOfMinute(created_at)",
        AnalyticsRange::H1 => "toStartOfFiveMinutes(created_at)",
        AnalyticsRange::H12 => "toStartOfHour(created_at)",
        AnalyticsRange::D1 => "toStartOfHour(created_at)",
        AnalyticsRange::W1 => "toStartOfDay(created_at)",
    }
}

pub fn query_bucket_select_expr(query: &AnalyticsQuery, start_ms: i64, end_ms: i64) -> String {
    format!(
        "toUnixTimestamp({}) * 1000 AS bucket_ms",
        bucket_start_expr(query, start_ms, end_ms)
    )
}

/// Bucket index counted from an arbitrary origin in fixed units, rather than from the wall clock.
///
/// Every other metric buckets by calendar time, which is what a time-range dashboard wants. A
/// billing cycle is not calendar time: its buckets are numbered from the instant the cycle opened,
/// and one "day" lasts `unit_ms` — 24 hours on a calendar cycle, a minute on a test cycle, so the
/// same pacing plays out faster without the query changing. `origin_ms` is where index 0 opens.
pub fn origin_bucket_select_expr(origin_ms: i64, unit_ms: i64) -> String {
    format!(
        "toInt64(intDiv(created_at_ms - {origin_ms}, {})) AS bucket_index",
        unit_ms.max(1)
    )
}

pub fn payment_audit_range(query: &PaymentAuditQuery) -> String {
    match query.range {
        AnalyticsRange::M15 => "15m".to_string(),
        AnalyticsRange::H1 => "1h".to_string(),
        AnalyticsRange::H12 => "12h".to_string(),
        AnalyticsRange::D1 => "1d".to_string(),
        AnalyticsRange::W1 => "1w".to_string(),
    }
}

pub fn payment_audit_summary_bucket_bounds(query: &PaymentAuditQuery) -> (i64, i64) {
    let (start_ms, end_ms) = effective_payment_audit_window_bounds(query);
    (
        start_ms.saturating_sub(PAYMENT_AUDIT_SUMMARY_BUCKET_MS.saturating_sub(1)),
        end_ms,
    )
}

#[cfg(test)]
mod tests {
    use crate::analytics::models::{AnalyticsQuery, AnalyticsRange, AnalyticsRoutingKind};

    use super::{
        effective_window_bounds, query_bucket_select_expr, window_bounds, DAY_MS, HOUR_MS,
        MINUTE_MS,
    };

    fn query() -> AnalyticsQuery {
        AnalyticsQuery {
            merchant_id: "m_123".to_string(),
            range: AnalyticsRange::H1,
            start_ms: None,
            end_ms: None,
            page: 1,
            page_size: 10,
            payment_method_type: None,
            payment_method: None,
            card_network: None,
            card_is_in: None,
            currency: None,
            country: None,
            auth_type: None,
            gateways: Vec::new(),
            routing_kind: AnalyticsRoutingKind::default(),
        }
    }

    #[test]
    fn effective_bounds_prefer_custom_window() {
        let mut query = query();
        query.start_ms = Some(100);
        query.end_ms = Some(200);
        assert_eq!(effective_window_bounds(&query), (100, 200));
    }

    #[test]
    fn a_window_falls_back_to_the_range_and_is_capped() {
        let range = AnalyticsRange::H1;
        // A valid custom window is kept.
        assert_eq!(
            window_bounds(Some(100), Some(200), &range, DAY_MS),
            (100, 200)
        );
        // A start at or after the end, or negative, falls back to the range before the end.
        let end = 10 * DAY_MS;
        for start in [Some(end), Some(end + 1), Some(-1), None] {
            assert_eq!(
                window_bounds(start, Some(end), &range, DAY_MS),
                (end - HOUR_MS, end),
                "{start:?}"
            );
        }
        // No window is longer than the cap.
        assert_eq!(
            window_bounds(Some(0), Some(end), &range, DAY_MS),
            (end - DAY_MS, end)
        );
        assert_eq!(
            window_bounds(None, Some(end), &AnalyticsRange::W1, DAY_MS),
            (end - DAY_MS, end)
        );
        // The end is never in the future.
        let (_, capped_end) = window_bounds(None, Some(i64::MAX), &range, DAY_MS);
        assert!(capped_end <= crate::analytics::service::now_ms());
    }

    #[test]
    fn preset_bucket_uses_fixed_helper() {
        let query = query();
        assert_eq!(
            query_bucket_select_expr(&query, 0, HOUR_MS),
            "toUnixTimestamp(toStartOfFiveMinutes(created_at)) * 1000 AS bucket_ms"
        );
    }

    #[test]
    fn custom_bucket_uses_interval_helper() {
        let mut query = query();
        query.start_ms = Some(0);
        query.end_ms = Some(15 * MINUTE_MS);
        assert_eq!(
            query_bucket_select_expr(&query, 0, 15 * MINUTE_MS),
            "toUnixTimestamp(toStartOfMinute(created_at)) * 1000 AS bucket_ms"
        );
    }

    #[test]
    fn custom_long_bucket_stays_day_aligned() {
        let mut query = query();
        query.start_ms = Some(0);
        query.end_ms = Some(10 * DAY_MS);
        assert_eq!(
            query_bucket_select_expr(&query, 0, 10 * DAY_MS),
            "toUnixTimestamp(toStartOfDay(created_at)) * 1000 AS bucket_ms"
        );
    }
}
