use std::collections::HashMap;

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use super::clock::PACE_WINDOW_DAYS;
use super::nudge::BlockedCommitment;
use crate::analytics::clickhouse::metrics::commitment_audit::forecast_events;
use crate::analytics::models::{
    CommitmentAnalytics, CommitmentAnalyticsQuery, CommitmentAuditEvent, CommitmentAuditKind,
    CommitmentDayVolume, CommitmentImpactData, CommitmentWindowTotals,
};
use crate::app::get_tenant_app_state;
use crate::logger;

pub const TTL_SECS: u64 = 2 * 3600;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub at_ms: i64,
    pub gateway: String,
    pub amount: f64,
    pub steered: bool,
    pub sr_head: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked: Vec<BlockedCommitment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forecast {
    pub at_ms: i64,
    pub details: String,
}

pub struct TestCycleLog<'a> {
    merchant_id: &'a str,
}

impl<'a> TestCycleLog<'a> {
    pub fn new(merchant_id: &'a str) -> Self {
        Self { merchant_id }
    }

    pub async fn record_decision(&self, decision: &Decision) {
        Self::push(self.decisions_key(), decision.at_ms, decision).await;
    }

    pub async fn record_forecast(&self, forecast: &Forecast) {
        Self::push(self.forecasts_key(), forecast.at_ms, forecast).await;
    }

    pub async fn decisions(&self, from_ms: i64) -> Result<Vec<Decision>, String> {
        Self::load(self.decisions_key(), from_ms).await
    }

    pub async fn trim(&self, cycle_ms: i64, day_ms: i64, now_ms: i64) {
        let keep_from = now_ms.saturating_sub(Self::keep_ms(cycle_ms, day_ms));
        let state = get_tenant_app_state().await;
        for key in [self.decisions_key(), self.forecasts_key()] {
            if let Err(error) = state.redis_conn.zrem_below_score(&key, keep_from).await {
                logger::error!(
                    tag = "volume_commitment",
                    "could not trim test-cycle events in redis ({key}): {error:?}"
                );
            }
        }
    }

    pub async fn analytics(&self, query: &CommitmentAnalyticsQuery) -> CommitmentAnalytics {
        if query.windows.is_empty() {
            CommitmentAnalytics::default()
        } else {
            let from_ms = query.span_ms().map_or(0, |(start, _)| start);
            let (decisions, forecasts) = futures::join!(
                Self::load::<Decision>(self.decisions_key(), from_ms),
                Self::load::<Forecast>(self.forecasts_key(), from_ms),
            );
            let (decisions, forecasts) = (self.or_empty(decisions), self.or_empty(forecasts));
            CommitmentAnalytics {
                series: Self::series(&decisions, query),
                audit: Self::audit(&decisions, &forecasts, query),
            }
        }
    }

    pub async fn impact(&self, query: &CommitmentAnalyticsQuery) -> CommitmentImpactData {
        if query.windows.is_empty() {
            CommitmentImpactData::default()
        } else {
            let previous = query.previous_cycle();
            let from_ms = previous.span_ms().map_or(0, |(start, _)| start);
            let decisions = self.or_empty(self.decisions(from_ms).await);
            CommitmentImpactData {
                before: Self::totals(&decisions, &previous),
                during: Self::totals(&decisions, query),
                baseline_days: Self::series(&decisions, &previous.at_resolution(1)),
                cycle_days: Self::series(&decisions, &query.at_resolution(1)),
            }
        }
    }

    fn decisions_key(&self) -> String {
        format!("vc_test_cycle_decision_log_{}", self.merchant_id)
    }

    fn forecasts_key(&self) -> String {
        format!("vc_test_cycle_forecast_log_{}", self.merchant_id)
    }

    fn keep_ms(cycle_ms: i64, day_ms: i64) -> i64 {
        cycle_ms
            .saturating_mul(2)
            .max(day_ms.saturating_mul(i64::from(PACE_WINDOW_DAYS)))
    }

    async fn push(key: String, at_ms: i64, value: &impl Serialize) {
        if let Ok(mut entry) = serde_json::to_value(value) {
            entry["id"] = crate::analytics::next_event_id().into();
            let state = get_tenant_app_state().await;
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
    }

    async fn load<T: DeserializeOwned>(key: String, from_ms: i64) -> Result<Vec<T>, String> {
        let state = get_tenant_app_state().await;
        let raw = state
            .redis_conn
            .zrange_from_score(&key, from_ms)
            .await
            .map_err(|error| format!("{error:?}"))?;
        Ok(raw
            .iter()
            .filter_map(|entry| serde_json::from_str(entry).ok())
            .collect())
    }

    fn or_empty<T>(&self, read: Result<Vec<T>, String>) -> Vec<T> {
        read.unwrap_or_else(|error| {
            logger::error!(
                tag = "volume_commitment",
                merchant_id = self.merchant_id,
                "could not read test-cycle events from redis: {error}"
            );
            Vec::new()
        })
    }

    fn series(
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
                if let Ok(day_index) = u32::try_from(bucket_index / per_day) {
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
        }
        let mut series: Vec<CommitmentDayVolume> = buckets.into_values().collect();
        series.sort_by(|a, b| {
            a.day
                .total_cmp(&b.day)
                .then_with(|| a.connector.cmp(&b.connector))
        });
        series
    }

    fn totals(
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
                for gate in d
                    .blocked
                    .iter()
                    .filter(|block| block.connector == window.connector)
                    .filter_map(|block| serde_json::to_value(block.gate).ok())
                    .filter_map(|gate| gate.as_str().map(str::to_string))
                {
                    touched = true;
                    *t.blocked.entry(gate).or_default() += 1;
                }
            }
            if touched {
                by_connector.insert(window.connector.clone(), t);
            }
        }
        let mut totals: Vec<CommitmentWindowTotals> = by_connector.into_values().collect();
        totals.sort_by(|a, b| a.connector.cmp(&b.connector));
        totals
    }

    fn audit(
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
}
