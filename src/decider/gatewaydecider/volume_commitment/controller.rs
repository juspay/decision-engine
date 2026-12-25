use std::collections::{BTreeSet, HashMap, HashSet};

use chrono::Utc;
use futures::FutureExt;
use serde::{Deserialize, Serialize};

use super::clock::{RunId, PACE_WINDOW_DAYS};
use super::inputs::{CommitmentInputs, MeasuredVolume, TrafficRates};
use super::plan::{DroppedPsp, PspPlan, SteeringPlan};
use super::test_cycle_log::{Forecast, TestCycleLog};
use super::volume::VolumeError;
use super::Deps;
use crate::analytics::{
    AnalyticsFlowContext, AnalyticsRoute, ApiFlow, DomainAnalyticsEvent, FlowType,
};
use crate::logger;

const PLAN_FRESH_FOR_INTERVALS: u64 = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MerchantRun {
    pub merchant_id: String,
    pub psps_tracked: usize,
    pub psps_steering: usize,
    pub psps_dropped: usize,
    pub next_run_in_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunReport {
    pub merchants_processed: usize,
    pub merchants_skipped: usize,
    pub merchants_failed: usize,
    pub next_run_in_secs: u64,
    pub merchants: Vec<MerchantRun>,
}

#[derive(PartialEq)]
struct AuditedDecision<'a> {
    run_id: &'a str,
    contract_anchor_ms: i64,
    tracked: usize,
    steering: BTreeSet<&'a str>,
    dropped: BTreeSet<&'a str>,
}

impl<'a> AuditedDecision<'a> {
    fn of(plan: &'a SteeringPlan) -> Self {
        Self {
            run_id: &plan.run_id,
            contract_anchor_ms: plan.contract_anchor_ms,
            tracked: plan.psps.len(),
            steering: plan
                .needing_steering()
                .map(|p| p.connector.as_str())
                .collect(),
            dropped: plan.dropped.iter().map(|d| d.connector.as_str()).collect(),
        }
    }
}

struct Verdicts {
    kept: Vec<PspPlan>,
    dropped: Vec<DroppedPsp>,
    flagged_unreachable: Vec<String>,
    flagged_reachable: Vec<String>,
}

impl Verdicts {
    // A PSP is dropped only after two runs in a row find it unreachable, and back only after two find it reachable.
    fn confirm(
        mut kept: Vec<PspPlan>,
        new_drops: Vec<DroppedPsp>,
        all_psps: &[PspPlan],
        previous: Option<&SteeringPlan>,
        forward_daily: f64,
    ) -> Self {
        let previously_flagged: HashSet<&str> = previous
            .map(|prev| {
                prev.flagged_unreachable
                    .iter()
                    .map(String::as_str)
                    .collect()
            })
            .unwrap_or_default();
        let previously_reachable: HashSet<&str> = previous
            .map(|prev| prev.flagged_reachable.iter().map(String::as_str).collect())
            .unwrap_or_default();
        let previously_dropped: HashMap<&str, &DroppedPsp> = previous
            .map(|prev| {
                prev.dropped
                    .iter()
                    .map(|d| (d.connector.as_str(), d))
                    .collect()
            })
            .unwrap_or_default();

        let by_connector: HashMap<&str, &PspPlan> = all_psps
            .iter()
            .map(|psp| (psp.connector.as_str(), psp))
            .collect();

        let flagged_unreachable: Vec<String> =
            new_drops.iter().map(|d| d.connector.clone()).collect();
        let (mut dropped, reprieved): (Vec<_>, Vec<_>) = new_drops
            .into_iter()
            .partition(|d| previously_flagged.contains(d.connector.as_str()));
        for psp in reprieved {
            if let Some(restored) = by_connector.get(psp.connector.as_str()) {
                kept.push((*restored).clone());
            }
        }

        let (returning, staying): (Vec<PspPlan>, Vec<PspPlan>) = kept
            .into_iter()
            .partition(|psp| previously_dropped.contains_key(psp.connector.as_str()));
        let mut kept = staying;
        let mut flagged_reachable = Vec::new();
        for psp in returning {
            let recovered = psp.is_reclaimable(forward_daily);
            if recovered && previously_reachable.contains(psp.connector.as_str()) {
                kept.push(psp);
            } else {
                if recovered {
                    flagged_reachable.push(psp.connector.clone());
                }
                if let Some(already) = previously_dropped.get(psp.connector.as_str()) {
                    dropped.push((*already).clone());
                }
            }
        }

        Self {
            kept,
            dropped,
            flagged_unreachable,
            flagged_reachable,
        }
    }
}

pub struct Forecaster<'a> {
    deps: &'a Deps,
}

impl<'a> Forecaster<'a> {
    pub fn new(deps: &'a Deps) -> Self {
        Self { deps }
    }

    pub async fn run_all(&self) -> RunReport {
        let mut report = RunReport {
            merchants_processed: 0,
            merchants_skipped: 0,
            merchants_failed: 0,
            next_run_in_secs: self.deps.config.default_interval_secs(),
            merchants: Vec::new(),
        };

        for merchant_id in self.deps.inputs.list_active().await {
            // One merchant's panic must not stop the run for the rest.
            match std::panic::AssertUnwindSafe(self.run_for_merchant(&merchant_id))
                .catch_unwind()
                .await
            {
                Ok(Ok(Some(run))) => {
                    report.merchants_processed += 1;
                    report.merchants.push(run);
                }
                Ok(Ok(None)) => report.merchants_skipped += 1,
                Ok(Err(_)) => report.merchants_failed += 1,
                Err(_) => {
                    report.merchants_failed += 1;
                    logger::error!(
                        tag = "volume_commitment",
                        merchant_id = merchant_id.as_str(),
                        "panic in volume commitment pass; the rest of the run continues"
                    );
                }
            }
        }

        if let Some(soonest) = report.merchants.iter().map(|m| m.next_run_in_secs).min() {
            report.next_run_in_secs = soonest;
        }
        report
    }

    pub async fn run_for_merchant(
        &self,
        merchant_id: &str,
    ) -> Result<Option<MerchantRun>, VolumeError> {
        match self.deps.inputs.load(merchant_id).await {
            None => Ok(None),
            Some(inputs) => {
                let plan = self.build_plan(&inputs).await?;
                Ok(Some(MerchantRun {
                    psps_tracked: plan.psps.len(),
                    psps_steering: plan.needing_steering().count(),
                    psps_dropped: plan.dropped.len(),
                    next_run_in_secs: inputs.forecast_every_secs(),
                    merchant_id: inputs.merchant_id,
                }))
            }
        }
    }

    pub async fn build_plan(&self, inputs: &CommitmentInputs) -> Result<SteeringPlan, VolumeError> {
        let (plan, measured, previous) = self.plan_with_previous(inputs).await?;
        let carried_over: Vec<String> = previous
            .as_ref()
            .filter(|prev| prev.run_id == plan.run_id)
            .map(|prev| prev.dropped.iter().map(|d| d.connector.clone()).collect())
            .unwrap_or_default();
        let newly_dropped: Vec<String> = plan
            .dropped
            .iter()
            .map(|d| d.connector.clone())
            .filter(|c| !carried_over.contains(c))
            .collect();
        plan.log(&measured, &newly_dropped);
        self.deps.state.store_plan(&inputs.merchant_id, &plan).await;
        let test_cycle_log = TestCycleLog::new(&inputs.merchant_id);
        if inputs.is_test_cycle() {
            test_cycle_log
                .trim(
                    inputs.longest_cycle_ms(),
                    inputs.day().ms(),
                    Utc::now().timestamp_millis(),
                )
                .await;
        }
        if previous
            .as_ref()
            .is_none_or(|prev| AuditedDecision::of(prev) != AuditedDecision::of(&plan))
        {
            let details = plan.audit_details();
            if inputs.is_test_cycle() {
                test_cycle_log
                    .record_forecast(&Forecast {
                        at_ms: Utc::now().timestamp_millis(),
                        details: details.clone(),
                    })
                    .await;
            }
            plan.emit_audit(details);
        }
        Ok(plan)
    }

    pub async fn compute_plan(
        &self,
        inputs: &CommitmentInputs,
    ) -> Result<(SteeringPlan, MeasuredVolume), VolumeError> {
        let (plan, measured, _) = self.plan_with_previous(inputs).await?;
        Ok((plan, measured))
    }

    async fn plan_with_previous(
        &self,
        inputs: &CommitmentInputs,
    ) -> Result<(SteeringPlan, MeasuredVolume, Option<SteeringPlan>), VolumeError> {
        let now = Utc::now();
        let measured = self
            .deps
            .volume
            .measure(
                &inputs.merchant_id,
                &inputs.commitments,
                PACE_WINDOW_DAYS,
                inputs.amount_scale,
            )
            .await
            .map_err(|error| {
                logger::error!(
                    tag = "volume_commitment",
                    merchant_id = inputs.merchant_id.as_str(),
                    "forecast skipped, the previous plan stands: {error}"
                );
                error
            })?;
        let previous = self.deps.state.load_plan(&inputs.merchant_id).await;

        let traffic = TrafficRates::read(&measured, inputs.expected_daily_traffic);

        let starting_pace = traffic.starting_pace(inputs.commitments.len());
        let mut psps = Vec::with_capacity(inputs.commitments.len());
        let mut longest_period = 0.0_f64;
        for commitment in &inputs.commitments {
            let (psp, days_left) = PspPlan::position(
                commitment,
                &measured,
                starting_pace,
                now,
                &inputs.merchant_id,
            );
            longest_period = longest_period.max(days_left);
            psps.push(psp);
        }

        let cycle_start_ms = inputs.cycle_start_ms();
        let first_day = inputs.day().index(cycle_start_ms, now.timestamp_millis()) < 1;
        let run_id = RunId::for_cycle(cycle_start_ms);
        let same_cycle = previous.as_ref().filter(|prev| {
            prev.run_id == run_id && prev.contract_anchor_ms == inputs.contract_anchor_ms
        });

        let all_psps = psps.clone();
        // Day one has no traffic rate yet, so nothing is dropped.
        let (kept, new_drops) = if first_day {
            (psps, Vec::new())
        } else {
            PspPlan::keep_affordable(psps, traffic, longest_period)
        };
        let Verdicts {
            mut kept,
            dropped,
            flagged_unreachable,
            flagged_reachable,
        } = Verdicts::confirm(
            kept,
            new_drops,
            &all_psps,
            same_cycle,
            traffic.forward_daily,
        );

        let now_ms = now.timestamp_millis();
        PspPlan::mark_who_needs_steering(&mut kept, now_ms);
        for psp in kept.iter_mut().filter(|p| p.needs_steering) {
            let already_today = measured.steered_today_for(&psp.connector);
            let divertible = traffic.divertible_daily(psp.routing_gives_daily);
            psp.steer_rate = psp.steer_rate_for(now_ms, already_today, divertible);
        }

        let computed_at = now.timestamp();
        let fresh_for = PLAN_FRESH_FOR_INTERVALS.saturating_mul(inputs.forecast_every_secs());

        let plan = SteeringPlan {
            merchant_id: inputs.merchant_id.clone(),
            run_id,
            contract_anchor_ms: inputs.contract_anchor_ms,
            computed_at_epoch_secs: computed_at,
            stale_after_epoch_secs: computed_at
                .saturating_add(i64::try_from(fresh_for).unwrap_or(i64::MAX))
                // A plan never outlives the cycle it was built for.
                .min(inputs.soonest_cycle_end_secs()),
            tolerance: inputs.tolerance,
            psps: kept,
            dropped,
            flagged_unreachable,
            flagged_reachable,
            day_secs: inputs.day_secs(),
        };

        Ok((plan, measured, previous))
    }
}

impl SteeringPlan {
    fn audit_details(&self) -> String {
        let steering: Vec<&str> = self
            .needing_steering()
            .map(|p| p.connector.as_str())
            .collect();
        let details = serde_json::json!({
            "runId": self.run_id,
            "tracked": self.psps.len(),
            "steering": steering,
            "dropped": self.dropped.iter().map(|d| serde_json::json!({
                "connector": d.connector,
                "reason": d.reason,
                "remaining": d.remaining,
                "reward": d.reward,
            })).collect::<Vec<_>>(),
        });
        details.to_string()
    }

    fn emit_audit(&self, details: String) {
        DomainAnalyticsEvent {
            merchant_id: Some(self.merchant_id.clone()),
            status: Some("success".to_string()),
            details: Some(details),
            ..DomainAnalyticsEvent::new(
                AnalyticsFlowContext::new(
                    ApiFlow::DynamicRouting,
                    FlowType::VolumeCommitmentForecast,
                ),
                AnalyticsRoute::UpdateGatewayScore,
            )
        }
        .emit();
    }

    fn log(&self, measured: &MeasuredVolume, newly_dropped: &[String]) {
        for psp in &self.psps {
            logger::debug!(
                tag = "volume_commitment",
                merchant_id = self.merchant_id.as_str(),
                connector = psp.connector.as_str(),
                "achieved={:.0} remaining={:.0} needed_daily={:.0} routing_gives_daily={:.0} \
                 needs_steering={} reward={:.0}",
                measured.achieved_for(&psp.connector),
                psp.remaining,
                psp.needed_daily,
                psp.routing_gives_daily,
                psp.needs_steering,
                psp.reward,
            );
        }

        for psp in self
            .dropped
            .iter()
            .filter(|d| newly_dropped.contains(&d.connector))
        {
            logger::info!(
                tag = "volume_commitment_dropped",
                merchant_id = self.merchant_id.as_str(),
                connector = psp.connector.as_str(),
                "remaining={:.0} reward={:.0} reason={}",
                psp.remaining,
                psp.reward,
                psp.reason,
            );
        }
    }
}
