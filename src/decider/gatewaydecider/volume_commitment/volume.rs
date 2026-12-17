use std::collections::HashMap;

use clickhouse::{Client, Row};
use masking::PeekInterface;
use serde::Deserialize;

use super::clock::{ContractDay, SECS_PER_DAY};
use super::inputs::{Commitment, MeasuredVolume};
use super::test_cycle_log::{Decision, TestCycleLog};
use crate::analytics::clickhouse::common::{
    fetch_all_with_upstream_retry, payment_amount_expr, DOMAIN_TABLE,
};
use crate::analytics::clickhouse::filters::partition_lower_bound;
use crate::analytics::clickhouse::guard;
use crate::analytics::clickhouse::query::{BoundQueryBuilder, FilterClause};
use crate::analytics::flow::FlowType;
use crate::config::ClickHouseAnalyticsConfig;
use crate::decider::gatewaydecider::types::GatewayDeciderApproach;
use crate::logger;

pub static STEERED_APPROACH: once_cell::sync::Lazy<String> =
    once_cell::sync::Lazy::new(|| GatewayDeciderApproach::SrSelectionVolumeCommitment.to_string());

static STEERED_PRED: once_cell::sync::Lazy<String> =
    once_cell::sync::Lazy::new(|| format!("routing_approach = '{}'", *STEERED_APPROACH));
static UNAIDED_PRED: once_cell::sync::Lazy<String> = once_cell::sync::Lazy::new(|| {
    format!(
        "(routing_approach IS NULL OR routing_approach != '{}')",
        *STEERED_APPROACH
    )
});

#[derive(Debug, thiserror::Error)]
pub enum VolumeError {
    #[error("no volume source is configured (clickhouse analytics is disabled)")]
    Unavailable,
    #[error("could not read routed volume: {0}")]
    Read(String),
}

pub struct VolumeReader {
    client: Option<Client>,
}

impl VolumeReader {
    pub fn unavailable() -> Self {
        Self { client: None }
    }

    pub fn new(config: &ClickHouseAnalyticsConfig) -> Self {
        let mut client = Client::default()
            .with_url(config.url.clone())
            .with_database(config.database.clone())
            .with_user(config.user.clone());
        if let Some(password) = &config.password {
            client = client.with_password(password.peek().clone());
        }
        Self {
            client: Some(client),
        }
    }

    async fn measure_group(
        client: &Client,
        merchant_id: &str,
        connectors: &[String],
        cycle: Cycle,
        pace_window_days: u32,
        amount_scale: f64,
        into: &mut MeasuredVolume,
    ) -> Result<(), VolumeError> {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let pace_days = i64::from(pace_window_days.max(1));
        let recent_days = Windows::recent_traffic_days(cycle.days, pace_days);
        let windows = Windows::new(
            cycle.start_ms,
            now_ms,
            cycle.day_secs,
            pace_days,
            recent_days,
        );
        let from_ms = cycle
            .start_ms
            .min(windows.traffic_start_ms)
            .min(windows.recent_start_ms);

        let fetched = if cycle.day_secs < SECS_PER_DAY {
            TestCycleLog::new(merchant_id)
                .decisions(from_ms)
                .await
                .map(|log| {
                    VolumeRow::from_log(&log, from_ms, cycle.start_ms, windows, amount_scale)
                })
                .map_err(|error| format!("redis: {error}"))
        } else {
            let query =
                Self::volume_query(merchant_id, cycle.start_ms, from_ms, windows, amount_scale);
            fetch_all_with_upstream_retry::<VolumeRow>(query.build(&guard::bounded(client)))
                .await
                .map_err(|error| format!("clickhouse: {error:?}"))
        };
        match fetched {
            Ok(rows) => {
                Self::add_rows(rows, connectors, windows, now_ms, cycle, pace_days, into);
                Ok(())
            }
            Err(error) => {
                logger::error!(
                    tag = "volume_commitment",
                    merchant_id = merchant_id,
                    "could not read routed volume from {error}"
                );
                into.measurement_failed = true;
                Err(VolumeError::Read(error))
            }
        }
    }

    fn add_rows(
        rows: Vec<VolumeRow>,
        connectors: &[String],
        windows: Windows,
        now_ms: i64,
        cycle: Cycle,
        pace_days: i64,
        into: &mut MeasuredVolume,
    ) {
        let day_ms = ContractDay::new(cycle.day_secs).ms();
        let recent_days = Windows::recent_traffic_days(cycle.days, pace_days);
        let traffic_from_ms = Windows::covered_from(
            windows.traffic_start_ms,
            VolumeRow::first_seen(&rows, |r| r.traffic_first_ms),
        );
        let recent_from_ms = Windows::covered_from(
            windows.recent_start_ms,
            VolumeRow::first_seen(&rows, |r| r.recent_first_ms),
        );
        let pace_days_covered =
            Windows::elapsed_days(now_ms, windows.pace_start_ms, pace_days, day_ms);
        let traffic_days_covered =
            Windows::elapsed_days(now_ms, traffic_from_ms, pace_days, day_ms);
        let recent_days_covered =
            Windows::elapsed_days(now_ms, recent_from_ms, recent_days, day_ms);
        let mut group_daily = 0.0;
        let mut group_recent_daily = 0.0;
        for row in rows {
            if let Some(gateway) = row.gateway {
                group_daily += row.traffic_total.or_zero() / traffic_days_covered;
                group_recent_daily += row.recent_total.or_zero() / recent_days_covered;
                if connectors.iter().any(|c| c == &gateway) {
                    into.achieved
                        .insert(gateway.clone(), row.achieved.or_zero());
                    into.pace.insert(
                        gateway.clone(),
                        row.pace_total.or_zero() / pace_days_covered,
                    );
                    into.routing_gives_daily.insert(
                        gateway.clone(),
                        row.unaided_total.or_zero() / pace_days_covered,
                    );
                    into.steered_today
                        .insert(gateway, row.steered_today.or_zero());
                }
            }
        }

        let traffic_measured_ms = now_ms.saturating_sub(traffic_from_ms);
        let recent_measured_ms = now_ms.saturating_sub(recent_from_ms);
        if group_daily > 0.0 && traffic_measured_ms >= day_ms {
            into.total_daily = Some(match into.total_daily {
                Some(existing) => existing.max(group_daily),
                None => group_daily,
            });
        }
        if group_recent_daily > 0.0 && recent_measured_ms >= day_ms {
            into.recent_daily = Some(match into.recent_daily {
                Some(existing) => existing.max(group_recent_daily),
                None => group_recent_daily,
            });
        }
    }

    fn volume_query(
        merchant_id: &str,
        cycle_start_ms: i64,
        from_ms: i64,
        windows: Windows,
        amount_scale: f64,
    ) -> BoundQueryBuilder {
        let Windows {
            today_start_ms,
            traffic_start_ms,
            recent_start_ms,
            pace_start_ms,
        } = windows;
        let unaided = &*UNAIDED_PRED;
        let steered = &*STEERED_PRED;
        let amount = payment_amount_expr(amount_scale);

        let mut builder = BoundQueryBuilder::new(DOMAIN_TABLE);
        builder.extend_selects([
            "gateway".to_string(),
            format!("sumIf({amount}, created_at_ms >= {cycle_start_ms}) AS achieved"),
            format!("sumIf({amount}, created_at_ms >= {pace_start_ms}) AS pace_total"),
            format!(
                "sumIf({amount}, created_at_ms >= {pace_start_ms} AND {unaided}) \
                 AS unaided_total"
            ),
            format!(
                "sumIf({amount}, created_at_ms >= {today_start_ms} AND {steered}) \
                 AS steered_today"
            ),
            format!("sumIf({amount}, created_at_ms >= {traffic_start_ms}) AS traffic_total"),
            format!("sumIf({amount}, created_at_ms >= {recent_start_ms}) AS recent_total"),
            format!(
                "minIf(created_at_ms, created_at_ms >= {traffic_start_ms}) AS traffic_first_ms"
            ),
            format!("minIf(created_at_ms, created_at_ms >= {recent_start_ms}) AS recent_first_ms"),
        ]);
        builder.add_filter(FilterClause::eq("merchant_id", merchant_id.to_string()));
        builder.add_filter(FilterClause::raw(format!(
            "flow_type = '{}'",
            FlowType::DecideGatewayDecision.as_str()
        )));
        builder.add_filter(FilterClause::raw(format!("created_at_ms >= {from_ms}")));
        builder.add_filter(partition_lower_bound(from_ms));
        builder.extend_group_bys(["gateway"]);
        builder
    }

    pub async fn measure(
        &self,
        merchant_id: &str,
        commitments: &[Commitment],
        pace_window_days: u32,
        amount_scale: f64,
    ) -> Result<MeasuredVolume, VolumeError> {
        match &self.client {
            None => Err(VolumeError::Unavailable),
            Some(client) => {
                let mut measured = MeasuredVolume::default();

                let mut by_cycle: HashMap<(i64, i64, u64), Vec<String>> = HashMap::new();
                for commitment in commitments {
                    by_cycle
                        .entry((
                            commitment.period_start_ms,
                            commitment.period_end_ms,
                            commitment.day_secs,
                        ))
                        .or_default()
                        .push(commitment.connector.clone());
                }

                for ((cycle_start_ms, cycle_end_ms, day_secs), connectors) in by_cycle {
                    let cycle = Cycle {
                        start_ms: cycle_start_ms,
                        days: ContractDay::new(day_secs)
                            .days_in(cycle_start_ms, cycle_end_ms)
                            .round() as i64,
                        day_secs,
                    };
                    Self::measure_group(
                        client,
                        merchant_id,
                        &connectors,
                        cycle,
                        pace_window_days,
                        amount_scale,
                        &mut measured,
                    )
                    .await?;
                }
                Ok(measured)
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Cycle {
    start_ms: i64,
    days: i64,
    day_secs: u64,
}

#[derive(Debug, Deserialize, Row)]
struct VolumeRow {
    gateway: Option<String>,
    achieved: f64,
    pace_total: f64,
    unaided_total: f64,
    steered_today: f64,
    traffic_total: f64,
    recent_total: f64,
    traffic_first_ms: i64,
    recent_first_ms: i64,
}

impl VolumeRow {
    fn from_log(
        log: &[Decision],
        from_ms: i64,
        cycle_start_ms: i64,
        w: Windows,
        amount_scale: f64,
    ) -> Vec<Self> {
        let mut rows: HashMap<&str, Self> = HashMap::new();
        for d in log.iter().filter(|d| d.at_ms >= from_ms) {
            let amount = d.amount * amount_scale;
            let row = rows.entry(d.gateway.as_str()).or_insert_with(|| Self {
                gateway: Some(d.gateway.clone()),
                achieved: 0.0,
                pace_total: 0.0,
                unaided_total: 0.0,
                steered_today: 0.0,
                traffic_total: 0.0,
                recent_total: 0.0,
                traffic_first_ms: 0,
                recent_first_ms: 0,
            });
            let first = |seen: i64| {
                if seen == 0 {
                    d.at_ms
                } else {
                    seen.min(d.at_ms)
                }
            };
            if d.at_ms >= cycle_start_ms {
                row.achieved += amount;
            }
            if d.at_ms >= w.pace_start_ms {
                row.pace_total += amount;
                if !d.steered {
                    row.unaided_total += amount;
                }
            }
            if d.at_ms >= w.today_start_ms && d.steered {
                row.steered_today += amount;
            }
            if d.at_ms >= w.traffic_start_ms {
                row.traffic_total += amount;
                row.traffic_first_ms = first(row.traffic_first_ms);
            }
            if d.at_ms >= w.recent_start_ms {
                row.recent_total += amount;
                row.recent_first_ms = first(row.recent_first_ms);
            }
        }
        rows.into_values().collect()
    }

    fn first_seen(rows: &[Self], pick: fn(&Self) -> i64) -> Option<i64> {
        rows.iter().map(pick).filter(|ms| *ms > 0).min()
    }
}

trait FiniteOrZero {
    fn or_zero(self) -> f64;
}

impl FiniteOrZero for f64 {
    fn or_zero(self) -> f64 {
        if self.is_finite() {
            self
        } else {
            0.0
        }
    }
}

const MIN_RECENT_TRAFFIC_DAYS: i64 = 2;

#[derive(Debug, Clone, Copy)]
struct Windows {
    today_start_ms: i64,
    traffic_start_ms: i64,
    recent_start_ms: i64,
    pace_start_ms: i64,
}

impl Windows {
    fn new(
        cycle_start_ms: i64,
        now_ms: i64,
        day_secs: u64,
        pace_days: i64,
        recent_days: i64,
    ) -> Self {
        let day = ContractDay::new(day_secs);
        let day_ms = day.ms();
        let today_start_ms = cycle_start_ms + day.index(cycle_start_ms, now_ms) * day_ms;
        let traffic_start_ms =
            today_start_ms.saturating_sub(pace_days.saturating_sub(1).max(0) * day_ms);
        Self {
            today_start_ms,
            traffic_start_ms,
            recent_start_ms: now_ms.saturating_sub(recent_days * day_ms),
            pace_start_ms: traffic_start_ms.max(cycle_start_ms),
        }
    }

    fn recent_traffic_days(cycle_days: i64, pace_days: i64) -> i64 {
        (cycle_days / 4).clamp(
            MIN_RECENT_TRAFFIC_DAYS,
            pace_days.max(MIN_RECENT_TRAFFIC_DAYS),
        )
    }

    fn covered_from(window_start_ms: i64, first_seen_ms: Option<i64>) -> i64 {
        match first_seen_ms {
            Some(first) if first > window_start_ms => first,
            _ => window_start_ms,
        }
    }

    fn elapsed_days(now_ms: i64, window_start_ms: i64, max_days: i64, day_ms: i64) -> f64 {
        ((now_ms.saturating_sub(window_start_ms)) as f64 / day_ms.max(1) as f64)
            .clamp(1.0, max_days as f64)
    }
}
