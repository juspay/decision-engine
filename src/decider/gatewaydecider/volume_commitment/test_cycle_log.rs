//! Test-cycle traffic in Redis: a test contract day is shorter than the Kafka → ClickHouse lag.

use std::collections::HashMap;

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::analytics::clickhouse::metrics::commitment_audit::forecast_events;
use crate::analytics::models::{
    CommitmentAnalytics, CommitmentAnalyticsQuery, CommitmentAuditEvent, CommitmentAuditKind,
    CommitmentDayVolume, CommitmentImpactData, CommitmentWindowTotals,
};
use crate::logger;

/// Reset on every write, so only an idle log expires.
pub const TTL_SECS: u64 = 2 * 3600;

/// One decide-gateway decision, with the fields the commitment queries read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub at_ms: i64,
    pub gateway: String,
    /// As the request carried it; scaled per query, like `payment_amount_expr`.
    pub amount: f64,
    pub steered: bool,
    /// The PSP routing had picked before the nudge.
    pub sr_head: Option<String>,
    /// Set only on steered payments, the only ones the audit shows.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    pub run_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forecast {
    pub at_ms: i64,
    pub details: String,
}

fn decisions_key(merchant_id: &str) -> String {
    format!("vc_test_cycle_decision_log_{merchant_id}")
}

fn forecasts_key(merchant_id: &str) -> String {
    format!("vc_test_cycle_forecast_log_{merchant_id}")
}

async fn push(key: String, at_ms: i64, value: &impl Serialize) {
    let Ok(mut entry) = serde_json::to_value(value) else {
        return;
    };
    // Members are unique; the id keeps identical same-millisecond payments apart.
    entry["id"] = crate::analytics::next_event_id().into();
    let state = crate::app::get_tenant_app_state().await;
    if let Err(error) = state
        .redis_conn
        .zadd_with_ttl(&key, at_ms, entry.to_string(), TTL_SECS as i64)
        .await
    {
        logger::error!(
            tag = "volume_commitment",
            "could not record test-cycle event in redis ({key}): {error:?}"
        );
    }
}

/// Entries at `from_ms` or later, oldest first.
async fn load<T: DeserializeOwned>(key: String, from_ms: i64) -> Result<Vec<T>, String> {
    let state = crate::app::get_tenant_app_state().await;
    let raw = state
        .redis_conn
        .zrange_from_score(&key, from_ms)
        .await
        .map_err(|error| format!("{error:?}"))?;
    // An entry an older build wrote in another shape is skipped, not fatal.
    Ok(raw
        .iter()
        .filter_map(|entry| serde_json::from_str(entry).ok())
        .collect())
}

pub async fn record_decision(merchant_id: &str, decision: &Decision) {
    push(decisions_key(merchant_id), decision.at_ms, decision).await;
}

pub async fn record_forecast(merchant_id: &str, forecast: &Forecast) {
    push(forecasts_key(merchant_id), forecast.at_ms, forecast).await;
}

pub async fn decisions(merchant_id: &str, from_ms: i64) -> Result<Vec<Decision>, String> {
    load(decisions_key(merchant_id), from_ms).await
}

/// Drops entries older than any reader looks back: two cycles, or the pace window if longer.
pub async fn trim(merchant_id: &str, cycle_ms: i64, day_ms: i64, now_ms: i64) {
    let keep_from = now_ms.saturating_sub(keep_ms(cycle_ms, day_ms));
    let state = crate::app::get_tenant_app_state().await;
    for key in [decisions_key(merchant_id), forecasts_key(merchant_id)] {
        if let Err(error) = state.redis_conn.zrem_below_score(&key, keep_from).await {
            logger::error!(
                tag = "volume_commitment",
                "could not trim test-cycle events in redis ({key}): {error:?}"
            );
        }
    }
}

fn keep_ms(cycle_ms: i64, day_ms: i64) -> i64 {
    cycle_ms
        .saturating_mul(2)
        .max(day_ms.saturating_mul(i64::from(super::math::PACE_WINDOW_DAYS)))
}

/// The dashboard's series and audit, as `endpoints::volume_commitment::load` returns them.
pub async fn analytics(query: &CommitmentAnalyticsQuery) -> CommitmentAnalytics {
    if query.windows.is_empty() {
        return CommitmentAnalytics::default();
    }
    let from_ms = query.span_ms().map_or(0, |(start, _)| start);
    let (decisions, forecasts) = futures::join!(
        load::<Decision>(decisions_key(&query.merchant_id), from_ms),
        load::<Forecast>(forecasts_key(&query.merchant_id), from_ms),
    );
    let (decisions, forecasts) = (log_err(query, decisions), log_err(query, forecasts));
    CommitmentAnalytics {
        series: series(&decisions, query),
        audit: audit(&decisions, &forecasts, query),
    }
}

/// The impact view, as `endpoints::volume_commitment::load_impact` returns it.
pub async fn impact(query: &CommitmentAnalyticsQuery) -> CommitmentImpactData {
    if query.windows.is_empty() {
        return CommitmentImpactData::default();
    }
    let previous = query.previous_cycle();
    let from_ms = previous.span_ms().map_or(0, |(start, _)| start);
    let decisions = log_err(query, decisions(&query.merchant_id, from_ms).await);
    CommitmentImpactData {
        before: totals(&decisions, &previous),
        during: totals(&decisions, query),
        baseline_days: series(&decisions, &previous.at_resolution(1)),
        cycle_days: series(&decisions, &query.at_resolution(1)),
    }
}

fn log_err<T>(query: &CommitmentAnalyticsQuery, read: Result<Vec<T>, String>) -> Vec<T> {
    read.unwrap_or_else(|error| {
        logger::error!(
            tag = "volume_commitment",
            merchant_id = query.merchant_id.as_str(),
            "could not read test-cycle events from redis: {error}"
        );
        Vec::new()
    })
}

/// `commitment_series::load` over the log.
pub fn series(
    decisions: &[Decision],
    query: &CommitmentAnalyticsQuery,
) -> Vec<CommitmentDayVolume> {
    let per_day = i64::from(query.per_day.max(1));
    let mut buckets: HashMap<(String, i64), CommitmentDayVolume> = HashMap::new();
    for window in &query.windows {
        let day_ms = (window.day_secs.max(1) as i64).saturating_mul(1000);
        let bucket_ms = (day_ms / per_day).max(1);
        for d in decisions.iter().filter(|d| {
            d.gateway == window.connector
                && d.at_ms >= window.cycle_start_ms
                && d.at_ms < window.cycle_end_ms
        }) {
            let bucket_index = (d.at_ms - window.cycle_start_ms) / bucket_ms;
            let Ok(day_index) = u32::try_from(bucket_index / per_day) else {
                continue;
            };
            let amount = d.amount * query.amount_scale;
            let point = buckets
                .entry((d.gateway.clone(), bucket_index))
                .or_insert_with(|| CommitmentDayVolume {
                    connector: d.gateway.clone(),
                    day_index,
                    day: bucket_index as f64 / per_day as f64,
                    total: 0.0,
                    steered: 0.0,
                    payments: 0,
                    steered_payments: 0,
                });
            point.total += amount;
            point.payments += 1;
            if d.steered {
                point.steered += amount;
                point.steered_payments += 1;
            }
        }
    }
    let mut series: Vec<CommitmentDayVolume> = buckets.into_values().collect();
    series.sort_by(|a, b| {
        a.day
            .total_cmp(&b.day)
            .then_with(|| a.connector.cmp(&b.connector))
    });
    series
}

/// `commitment_impact::load` over the log; ceded = steered payments whose SR head was this PSP.
pub fn totals(
    decisions: &[Decision],
    query: &CommitmentAnalyticsQuery,
) -> Vec<CommitmentWindowTotals> {
    let mut by_connector: HashMap<String, CommitmentWindowTotals> = HashMap::new();
    for window in query
        .windows
        .iter()
        .filter(|w| w.cycle_end_ms > w.cycle_start_ms)
    {
        let mut t = CommitmentWindowTotals {
            connector: window.connector.clone(),
            ..Default::default()
        };
        let mut touched = false;
        for d in decisions
            .iter()
            .filter(|d| d.at_ms >= window.cycle_start_ms && d.at_ms < window.cycle_end_ms)
        {
            let amount = d.amount * query.amount_scale;
            if d.gateway == window.connector {
                touched = true;
                t.payments += 1;
                t.volume += amount;
                if d.steered {
                    t.steered_payments += 1;
                    t.steered_volume += amount;
                }
            }
            if d.steered && d.sr_head.as_deref() == Some(window.connector.as_str()) {
                touched = true;
                t.ceded_payments += 1;
                t.ceded_volume += amount;
            }
        }
        // ClickHouse returns no row for a PSP with no traffic; keep the same shape.
        if touched {
            by_connector.insert(window.connector.clone(), t);
        }
    }
    let mut totals: Vec<CommitmentWindowTotals> = by_connector.into_values().collect();
    totals.sort_by(|a, b| a.connector.cmp(&b.connector));
    totals
}

/// `commitment_audit::load` over the log: forecasts and steers in the viewed span, newest first.
pub fn audit(
    decisions: &[Decision],
    forecasts: &[Forecast],
    query: &CommitmentAnalyticsQuery,
) -> Vec<CommitmentAuditEvent> {
    let limit = usize::try_from(query.audit_limit).unwrap_or(usize::MAX);
    let in_span = |at_ms: i64| {
        query
            .span_ms()
            .is_none_or(|(start, end)| at_ms >= start && at_ms < end)
    };

    let mut recent_forecasts: Vec<&Forecast> =
        forecasts.iter().filter(|f| in_span(f.at_ms)).collect();
    recent_forecasts.sort_by_key(|f| std::cmp::Reverse(f.at_ms));
    let mut events: Vec<CommitmentAuditEvent> = recent_forecasts
        .into_iter()
        .take(limit)
        .flat_map(|f| forecast_events(f.at_ms, Some(&f.details)))
        .collect();

    let mut steers: Vec<&Decision> = decisions
        .iter()
        .filter(|d| d.steered && in_span(d.at_ms))
        .collect();
    steers.sort_by_key(|d| std::cmp::Reverse(d.at_ms));
    events.extend(steers.into_iter().take(limit).map(|d| {
        let amount = d.amount * query.amount_scale;
        CommitmentAuditEvent {
            at_epoch_ms: d.at_ms,
            kind: CommitmentAuditKind::Steered,
            run_id: d.run_id.clone().filter(|r| !r.is_empty()),
            connector: Some(d.gateway.clone()),
            message: if d.reason.is_empty() {
                format!("Steered a payment of {amount:.0} to {}.", d.gateway)
            } else {
                d.reason.clone()
            },
            amount: Some(amount),
        }
    }));

    events.sort_by_key(|e| std::cmp::Reverse(e.at_epoch_ms));
    events.truncate(limit);
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analytics::models::CommitmentWindow;

    const DAY: i64 = 60_000; // a 60s test-cycle day

    fn query(per_day: u32) -> CommitmentAnalyticsQuery {
        CommitmentAnalyticsQuery {
            merchant_id: "m".into(),
            windows: vec![CommitmentWindow {
                connector: "adyen".into(),
                cycle_start_ms: 10 * DAY,
                cycle_end_ms: 20 * DAY,
                day_secs: 60,
            }],
            per_day,
            audit_limit: 100,
            steered_approach: String::new(),
            amount_scale: 100.0,
        }
    }

    fn decision(at_ms: i64, gateway: &str, steered: bool, sr_head: &str) -> Decision {
        Decision {
            at_ms,
            gateway: gateway.into(),
            amount: 2.0,
            steered,
            sr_head: Some(sr_head.into()),
            reason: if steered {
                "moved".into()
            } else {
                String::new()
            },
            run_id: Some("r1".into()),
        }
    }

    #[test]
    fn series_buckets_from_cycle_start_and_ignores_other_cycles_and_psps() {
        let log = vec![
            decision(10 * DAY + 1, "adyen", false, "adyen"),
            decision(10 * DAY + 2, "adyen", true, "stripe"),
            decision(12 * DAY + 5, "adyen", false, "adyen"),
            decision(10 * DAY + 3, "stripe", false, "stripe"), // not a commitment here
            decision(9 * DAY, "adyen", false, "adyen"),        // previous cycle
            decision(20 * DAY, "adyen", false, "adyen"),       // next cycle
        ];
        let s = series(&log, &query(1));
        assert_eq!(s.len(), 2);
        assert_eq!(
            (s[0].day_index, s[0].payments, s[0].steered_payments),
            (0, 2, 1)
        );
        assert_eq!((s[0].total, s[0].steered), (400.0, 200.0));
        assert_eq!((s[1].day_index, s[1].payments), (2, 1));

        // Two buckets a day.
        let s = series(
            &[decision(12 * DAY + DAY / 2, "adyen", false, "adyen")],
            &query(2),
        );
        assert_eq!((s[0].day_index, s[0].day), (2, 2.5));
    }

    #[test]
    fn totals_split_steered_and_ceded() {
        let log = vec![
            decision(11 * DAY, "adyen", false, "adyen"),
            decision(11 * DAY, "adyen", true, "stripe"),
            decision(11 * DAY, "stripe", true, "adyen"), // adyen ceded this one
            decision(5 * DAY, "adyen", false, "adyen"),  // outside the cycle
        ];
        let t = totals(&log, &query(1));
        assert_eq!(t.len(), 1);
        assert_eq!(
            (t[0].payments, t[0].steered_payments, t[0].ceded_payments),
            (2, 1, 1)
        );
        assert_eq!((t[0].volume, t[0].ceded_volume), (400.0, 200.0));

        let before = totals(&log, &query(1).previous_cycle());
        assert_eq!(before[0].payments, 1);
        assert!(totals(&[], &query(1)).is_empty());
    }

    #[test]
    fn the_log_reaches_back_two_cycles_or_the_pace_window() {
        assert_eq!(keep_ms(20_000, 10_000), 70_000);
        assert_eq!(keep_ms(40_000, 10_000), 80_000);
    }

    #[test]
    fn audit_merges_forecasts_and_steers_newest_first() {
        let log = vec![
            decision(11 * DAY, "adyen", true, "stripe"),
            decision(12 * DAY, "adyen", false, "adyen"),
        ];
        let forecasts = vec![
            Forecast {
                at_ms: 13 * DAY,
                details: r#"{"runId":"r1","tracked":1,"steering":["adyen"],"dropped":[]}"#.into(),
            },
            Forecast {
                at_ms: 2 * DAY,
                details: "{}".into(),
            }, // before the span
        ];
        let a = audit(&log, &forecasts, &query(1));
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].kind, CommitmentAuditKind::Forecast);
        assert_eq!(a[1].kind, CommitmentAuditKind::Steered);
        assert_eq!((a[1].message.as_str(), a[1].amount), ("moved", Some(200.0)));
    }
}
