use crate::custom_extractors::MerchantFromPath;
use std::collections::HashMap;

use crate::custom_extractors::Json;
use axum::extract::Query;
use axum::http::StatusCode;
use axum::Extension;
use futures::FutureExt;
use serde::{Deserialize, Serialize};

use crate::analytics::models::{
    CommitmentAnalytics, CommitmentAnalyticsQuery, CommitmentAuditEvent, CommitmentAuditKind,
    CommitmentDayVolume, CommitmentImpactData, CommitmentWindow,
};
use crate::auth::AuthContext;
use crate::decider::gatewaydecider::volume_commitment;
use crate::error::RouteError;
use volume_commitment::clock::{Cycle, RunId, PACE_WINDOW_DAYS};
use volume_commitment::controller::{Forecaster, RunReport};
use volume_commitment::test_cycle_log::TestCycleLog;
use volume_commitment::{Commitment, CommitmentInputs, Deps, SteeringPlan, STEERED_APPROACH};

const AUDIT_EVENT_WINDOW: u64 = 500;
const MAX_BUCKETS_PER_DAY: u32 = 1440;
const UNNAMED_RUN: &str = "earlier";

#[derive(Debug, Deserialize)]
pub struct RunQuery {
    #[serde(default)]
    pub merchant_id: Option<String>,
}

async fn authorize_run(
    admin: bool,
    session: Option<&AuthContext>,
    merchant_id: Option<&str>,
) -> Result<(), RouteError> {
    match (session, merchant_id) {
        _ if admin => Ok(()),
        (_, None) => Err(RouteError::new(
            StatusCode::FORBIDDEN,
            "running a forecast for every merchant needs the admin secret",
        )),
        (Some(context), Some(merchant_id)) => {
            let reached = crate::auth::authorize_merchant_id(Some(context), merchant_id).await;
            reached.map(|_| ()).map_err(|_| {
                RouteError::new(
                    StatusCode::FORBIDDEN,
                    "this session may only run its merchant and that merchant's sub-merchants",
                )
            })
        }
        (None, Some(_)) => Err(RouteError::new(
            StatusCode::UNAUTHORIZED,
            "running a forecast needs a session, an api key, or the admin secret",
        )),
    }
}

pub async fn run_forecast(
    admin: Option<Extension<crate::auth::AdminCaller>>,
    session: Option<Extension<AuthContext>>,
    Query(query): Query<RunQuery>,
) -> Result<Json<RunReport>, RouteError> {
    authorize_run(
        admin.is_some(),
        session.as_ref().map(|Extension(context)| context),
        query.merchant_id.as_deref(),
    )
    .await?;

    let deps = Deps::get().ok_or_else(|| {
        RouteError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "volume commitment is not configured in this process",
        )
    })?;

    let report = match query.merchant_id {
        None => Forecaster::new(deps).run_all().await,
        Some(merchant_id) => run_one(deps, &merchant_id).await,
    };
    Ok(Json(report))
}

async fn run_one(deps: &Deps, merchant_id: &str) -> RunReport {
    let outcome = std::panic::AssertUnwindSafe(Forecaster::new(deps).run_for_merchant(merchant_id))
        .catch_unwind()
        .await;

    let (processed, skipped, failed, merchants) = match outcome {
        Ok(Ok(Some(run))) => (1, 0, 0, vec![run]),
        Ok(Ok(None)) => (0, 1, 0, Vec::new()),
        Ok(Err(_)) => (0, 0, 1, Vec::new()),
        Err(_) => {
            crate::logger::error!(
                tag = "volume_commitment",
                merchant_id = merchant_id,
                "panic in volume commitment pass"
            );
            (0, 0, 1, Vec::new())
        }
    };

    RunReport {
        merchants_processed: processed,
        merchants_skipped: skipped,
        merchants_failed: failed,
        next_run_in_secs: merchants
            .first()
            .map(|run| run.next_run_in_secs)
            .unwrap_or_else(|| deps.config.default_interval_secs()),
        merchants,
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PspPacing {
    pub connector: String,
    pub goal: f64,
    pub achieved: f64,
    pub gap: f64,
    pub pace: f64,
    pub sr_volume: f64,
    pub floor_per_day: f64,
    pub steered_today: f64,
    pub steer_rate: f64,
    pub reward: f64,
    pub steering: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EliminatedPspView {
    pub connector: String,
    pub achieved: f64,
    pub gap: f64,
    pub reward: f64,
    pub reason: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeCommitmentView {
    pub merchant_id: String,
    pub active: bool,
    pub contract_configured: bool,
    pub feature_enabled: bool,
    pub expired: bool,
    pub computed_at_epoch_secs: Option<i64>,
    pub tolerance: Option<f64>,
    pub expected_daily_traffic: Option<f64>,
    pub measured_daily_traffic: Option<f64>,
    pub day_secs: Option<u64>,
    pub rule_id: Option<String>,
    pub reward_at_stake: f64,
    pub cycle_start: Option<String>,
    pub cycle_end: Option<String>,
    pub days_total: Option<u32>,
    pub currency: Option<String>,
    pub measurement_available: bool,
    pub psps: Vec<PspPacing>,
    pub eliminated: Vec<EliminatedPspView>,
}

fn view_from_plan(
    merchant_id: String,
    inputs: &CommitmentInputs,
    plan: &SteeringPlan,
    measured: &volume_commitment::MeasuredVolume,
) -> VolumeCommitmentView {
    let goals: HashMap<&str, f64> = inputs
        .commitments
        .iter()
        .map(|c| (c.connector.as_str(), c.goal))
        .collect();

    VolumeCommitmentView {
        active: true,
        contract_configured: true,
        computed_at_epoch_secs: Some(plan.computed_at_epoch_secs),
        tolerance: Some(plan.tolerance),
        reward_at_stake: plan
            .psps
            .iter()
            .map(|p| p.reward)
            .fold(0.0, |total, r| total + r),
        measured_daily_traffic: measured.total_daily,
        measurement_available: !measured.measurement_failed,
        psps: plan
            .psps
            .iter()
            .map(|entry| PspPacing {
                goal: goals.get(entry.connector.as_str()).copied().unwrap_or(0.0),
                achieved: measured.achieved_for(&entry.connector),
                gap: entry.remaining,
                pace: measured.pace_for(&entry.connector).unwrap_or(0.0),
                sr_volume: entry.routing_gives_daily,
                floor_per_day: entry.needed_daily,
                steer_rate: entry.steer_rate,
                steered_today: measured.steered_today_for(&entry.connector),
                reward: entry.reward,
                steering: entry.needs_steering,
                connector: entry.connector.clone(),
            })
            .collect(),
        eliminated: plan
            .dropped
            .iter()
            .map(|p| EliminatedPspView {
                connector: p.connector.clone(),
                achieved: measured.achieved_for(&p.connector),
                gap: p.remaining,
                reward: p.reward,
                reason: p.reason.clone(),
            })
            .collect(),
        ..pending(merchant_id, inputs)
    }
}

async fn pacing_view(merchant_id: String) -> VolumeCommitmentView {
    match Deps::get() {
        None => inactive(merchant_id),
        Some(deps) => {
            let feature_enabled = deps.inputs.feature_enabled(&merchant_id).await;
            match deps.inputs.load_configured(&merchant_id).await {
                None => VolumeCommitmentView {
                    feature_enabled,
                    ..inactive(merchant_id)
                },
                Some(inputs) if !feature_enabled => VolumeCommitmentView {
                    contract_configured: true,
                    expected_daily_traffic: Some(inputs.expected_daily_traffic),
                    day_secs: Some(inputs.day_secs()),
                    rule_id: Some(inputs.contract_rule_id.clone()),
                    ..inactive(merchant_id)
                },
                Some(inputs)
                    if !inputs
                        .is_scheduled(&deps.config, chrono::Utc::now().timestamp_millis()) =>
                {
                    VolumeCommitmentView {
                        expired: true,
                        ..pending(merchant_id, &inputs)
                    }
                }
                Some(inputs) => match current_plan(deps, &inputs).await {
                    None => pending(merchant_id, &inputs),
                    Some(plan) => live_view(deps, merchant_id, &inputs, &plan).await,
                },
            }
        }
    }
}

async fn live_view(
    deps: &Deps,
    merchant_id: String,
    inputs: &CommitmentInputs,
    plan: &SteeringPlan,
) -> VolumeCommitmentView {
    let measured = deps
        .volume
        .measure(
            &merchant_id,
            &inputs.commitments,
            PACE_WINDOW_DAYS,
            inputs.amount_scale,
        )
        .await
        .unwrap_or_else(|error| {
            crate::logger::warn!(
                tag = "volume_commitment",
                merchant_id = merchant_id.as_str(),
                "pacing card rendered without delivered volume: {error}"
            );
            volume_commitment::MeasuredVolume {
                measurement_failed: true,
                ..Default::default()
            }
        });

    view_from_plan(merchant_id, inputs, plan, &measured)
}

pub async fn get_projection(
    MerchantFromPath(merchant): MerchantFromPath,
) -> Result<Json<VolumeCommitmentView>, RouteError> {
    let merchant_id = merchant.as_str().to_string();
    let view = match Deps::get() {
        None => inactive(merchant_id),
        Some(deps) => {
            let feature_enabled = deps.inputs.feature_enabled(&merchant_id).await;
            match deps.inputs.load_configured(&merchant_id).await {
                None => VolumeCommitmentView {
                    feature_enabled,
                    ..inactive(merchant_id)
                },
                Some(inputs) => {
                    let (plan, measured) = Forecaster::new(deps)
                        .compute_plan(&inputs)
                        .await
                        .map_err(|error| {
                            RouteError::new(
                                StatusCode::SERVICE_UNAVAILABLE,
                                format!("delivered volume cannot be measured right now: {error}"),
                            )
                        })?;
                    VolumeCommitmentView {
                        active: feature_enabled,
                        feature_enabled,
                        ..view_from_plan(merchant_id, &inputs, &plan, &measured)
                    }
                }
            }
        }
    };
    Ok(Json(view))
}

async fn current_plan(deps: &Deps, inputs: &CommitmentInputs) -> Option<SteeringPlan> {
    deps.state
        .load_plan(&inputs.merchant_id)
        .await
        .filter(|plan| plan.contract_anchor_ms == inputs.contract_anchor_ms)
}

fn plan_covers_run(plan_run_id: &str, run_id: Option<&str>) -> bool {
    match run_id.filter(|r| RunId::start_ms(r).is_some()) {
        Some(wanted) => plan_run_id == wanted,
        None => true,
    }
}

async fn plan_for_run(
    deps: &Deps,
    inputs: &CommitmentInputs,
    run_id: Option<&str>,
) -> Option<SteeringPlan> {
    current_plan(deps, inputs)
        .await
        .filter(|plan| plan_covers_run(&plan.run_id, run_id))
}

fn pending(merchant_id: String, inputs: &CommitmentInputs) -> VolumeCommitmentView {
    let mut windows = inputs
        .commitments
        .iter()
        .map(|c| (c.cycle.start_ms, c.cycle.end_ms));
    let first = windows.next();
    let shared = first.filter(|first| windows.all(|w| w == *first));
    let (start_ms, end_ms) = (shared.map(|w| w.0), shared.map(|w| w.1));
    VolumeCommitmentView {
        active: true,
        contract_configured: true,
        feature_enabled: true,
        expected_daily_traffic: Some(inputs.expected_daily_traffic),
        day_secs: Some(inputs.day_secs()),
        rule_id: Some(inputs.contract_rule_id.clone()),
        cycle_start: start_ms.map(rfc3339),
        cycle_end: end_ms.map(rfc3339),
        days_total: start_ms.zip(end_ms).map(|(start_ms, end_ms)| {
            Cycle {
                start_ms,
                end_ms,
                day_secs: inputs.day_secs(),
            }
            .days_total()
        }),
        currency: inputs.currency.clone(),
        ..inactive(merchant_id)
    }
}

fn rfc3339(epoch_ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(epoch_ms)
        .map(|dt| dt.to_rfc3339())
        .unwrap_or_default()
}

fn inactive(merchant_id: String) -> VolumeCommitmentView {
    VolumeCommitmentView {
        merchant_id,
        active: false,
        contract_configured: false,
        feature_enabled: false,
        expired: false,
        computed_at_epoch_secs: None,
        tolerance: None,
        expected_daily_traffic: None,
        measured_daily_traffic: None,
        day_secs: None,
        rule_id: None,
        reward_at_stake: 0.0,
        cycle_start: None,
        cycle_end: None,
        days_total: None,
        currency: None,
        measurement_available: true,
        psps: Vec::new(),
        eliminated: Vec::new(),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorSeries {
    pub connector: String,
    pub goal: f64,
    pub reward: f64,
    pub reward_note: String,
    pub cycle_start: String,
    pub cycle_end: String,
    pub days_total: u32,
    pub eliminated: bool,
    pub points: Vec<CommitmentDayVolume>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesResponse {
    pub merchant_id: String,
    pub currency: Option<String>,
    pub day_secs: Option<u64>,
    pub connectors: Vec<ConnectorSeries>,
}

#[derive(Debug, Deserialize)]
pub struct SeriesQuery {
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub per_day: Option<u32>,
}

fn commitments_for_run(commitments: &[Commitment], run_id: Option<&str>) -> Vec<Commitment> {
    match run_id.and_then(RunId::start_ms) {
        Some(start_ms) => commitments
            .iter()
            .map(|c| Commitment {
                cycle: c.cycle.starting_at(start_ms),
                ..c.clone()
            })
            .collect(),
        None => commitments.to_vec(),
    }
}

fn read_store() -> Option<std::sync::Arc<dyn crate::analytics::store::AnalyticsReadStore>> {
    crate::app::APP_STATE
        .get()
        .map(|state| state.analytics_runtime.read_store())
}

async fn read_analytics(
    inputs: &CommitmentInputs,
    query: &CommitmentAnalyticsQuery,
) -> CommitmentAnalytics {
    match read_store() {
        _ if inputs.is_test_cycle() => TestCycleLog::new(&query.merchant_id).analytics(query).await,
        Some(store) => store.volume_commitment(query).await.unwrap_or_default(),
        None => CommitmentAnalytics::default(),
    }
}

async fn read_impact(
    inputs: &CommitmentInputs,
    query: &CommitmentAnalyticsQuery,
) -> CommitmentImpactData {
    match read_store() {
        _ if inputs.is_test_cycle() => TestCycleLog::new(&query.merchant_id).impact(query).await,
        Some(store) => store
            .volume_commitment_impact(query)
            .await
            .unwrap_or_default(),
        None => CommitmentImpactData::default(),
    }
}

fn analytics_query(
    inputs: &CommitmentInputs,
    commitments: &[Commitment],
    per_day: u32,
) -> CommitmentAnalyticsQuery {
    CommitmentAnalyticsQuery {
        merchant_id: inputs.merchant_id.clone(),
        windows: commitments
            .iter()
            .map(|c| CommitmentWindow {
                connector: c.connector.clone(),
                cycle_start_ms: c.cycle.start_ms,
                cycle_end_ms: c.cycle.end_ms,
                day_secs: c.cycle.day_secs,
            })
            .collect(),
        per_day,
        audit_limit: AUDIT_EVENT_WINDOW,
        steered_approach: STEERED_APPROACH.clone(),
        amount_scale: inputs.amount_scale,
    }
}

fn series_response(
    merchant_id: String,
    inputs: &CommitmentInputs,
    commitments: &[Commitment],
    eliminated: &[String],
    points: &[CommitmentDayVolume],
) -> SeriesResponse {
    SeriesResponse {
        merchant_id,
        currency: inputs.currency.clone(),
        day_secs: commitments.first().map(|c| c.cycle.day_secs),
        connectors: commitments
            .iter()
            .map(|commitment| ConnectorSeries {
                connector: commitment.connector.clone(),
                goal: commitment.goal,
                reward: commitment.reward,
                reward_note: commitment.reward_note.clone(),
                cycle_start: rfc3339(commitment.cycle.start_ms),
                cycle_end: rfc3339(commitment.cycle.end_ms),
                days_total: commitment.cycle.days_total(),
                eliminated: eliminated.contains(&commitment.connector),
                points: points
                    .iter()
                    .filter(|p| p.connector == commitment.connector)
                    .cloned()
                    .collect(),
            })
            .collect(),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSummary {
    pub run_id: String,
    pub started_at_epoch_ms: i64,
    pub last_activity_epoch_ms: i64,
    pub forecasts: usize,
    pub steers: usize,
    pub eliminations: usize,
    pub is_current: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditResponse {
    pub merchant_id: String,
    pub runs: Vec<RunSummary>,
    pub events: Vec<CommitmentAuditEvent>,
}

#[derive(Debug, Deserialize)]
pub struct RunScopedQuery {
    #[serde(default)]
    pub run_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardResponse {
    pub pacing: VolumeCommitmentView,
    pub series: SeriesResponse,
    pub audit: AuditResponse,
}

fn audit_response(
    merchant_id: String,
    all: Vec<CommitmentAuditEvent>,
    current_run: Option<String>,
    wanted_run: Option<&str>,
) -> AuditResponse {
    let mut order: Vec<String> = Vec::new();
    let mut summaries: HashMap<String, RunSummary> = HashMap::new();
    for event in &all {
        let run_id = event
            .run_id
            .clone()
            .unwrap_or_else(|| UNNAMED_RUN.to_string());
        let entry = summaries.entry(run_id.clone()).or_insert_with(|| {
            order.push(run_id.clone());
            RunSummary {
                started_at_epoch_ms: RunId::start_ms(&run_id).unwrap_or(event.at_epoch_ms),
                last_activity_epoch_ms: event.at_epoch_ms,
                is_current: current_run.as_deref() == Some(run_id.as_str()),
                run_id,
                forecasts: 0,
                steers: 0,
                eliminations: 0,
            }
        });
        entry.last_activity_epoch_ms = entry.last_activity_epoch_ms.max(event.at_epoch_ms);
        match event.kind {
            CommitmentAuditKind::Forecast => entry.forecasts += 1,
            CommitmentAuditKind::Steered => entry.steers += 1,
            CommitmentAuditKind::Eliminated => entry.eliminations += 1,
        }
    }

    let mut runs: Vec<RunSummary> = order
        .into_iter()
        .filter_map(|id| summaries.remove(&id))
        .collect();
    runs.sort_by_key(|run| std::cmp::Reverse(run.started_at_epoch_ms));

    let events = match wanted_run {
        Some(wanted) => all
            .into_iter()
            .filter(|e| e.run_id.as_deref().unwrap_or(UNNAMED_RUN) == wanted)
            .collect(),
        None => all,
    };

    AuditResponse {
        merchant_id,
        runs,
        events,
    }
}

async fn dashboard_parts(
    deps: &Deps,
    merchant_id: &str,
    run_id: Option<&str>,
    per_day: u32,
) -> Option<(
    CommitmentInputs,
    Vec<Commitment>,
    Vec<String>,
    CommitmentAnalytics,
    Option<String>,
)> {
    let inputs = deps.inputs.load(merchant_id).await?;
    let eliminated: Vec<String> = current_plan(deps, &inputs)
        .await
        .map(|plan| plan.dropped.iter().map(|d| d.connector.clone()).collect())
        .unwrap_or_default();
    let commitments = commitments_for_run(&inputs.commitments, run_id);
    let query = analytics_query(&inputs, &commitments, per_day);
    let analytics = read_analytics(&inputs, &query).await;
    let current_run = deps
        .state
        .load_plan(merchant_id)
        .await
        .map(|plan| plan.run_id);
    Some((inputs, commitments, eliminated, analytics, current_run))
}

pub async fn get_dashboard(
    MerchantFromPath(merchant): MerchantFromPath,
    Query(query): Query<SeriesQuery>,
) -> Result<Json<DashboardResponse>, RouteError> {
    let merchant_id = merchant.as_str().to_string();
    let pacing = pacing_view(merchant_id.clone()).await;
    let per_day = query.per_day.unwrap_or(1).clamp(1, MAX_BUCKETS_PER_DAY);
    let parts = match Deps::get() {
        Some(deps) => dashboard_parts(deps, &merchant_id, query.run_id.as_deref(), per_day).await,
        None => None,
    };

    let (series, audit) = match parts {
        Some((inputs, commitments, eliminated, analytics, current_run)) => (
            series_response(
                merchant_id.clone(),
                &inputs,
                &commitments,
                &eliminated,
                &analytics.series,
            ),
            audit_response(
                merchant_id,
                analytics.audit,
                current_run,
                query.run_id.as_deref(),
            ),
        ),
        None => (
            SeriesResponse {
                merchant_id: merchant_id.clone(),
                currency: None,
                day_secs: None,
                connectors: Vec::new(),
            },
            AuditResponse {
                merchant_id,
                runs: Vec::new(),
                events: Vec::new(),
            },
        ),
    };
    Ok(Json(DashboardResponse {
        pacing,
        series,
        audit,
    }))
}

#[derive(Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ImpactSlice {
    pub payments: u64,
    pub volume: f64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorImpact {
    pub connector: String,
    pub goal: f64,
    pub reward: f64,
    pub eliminated: bool,
    pub steering: bool,
    pub before: ImpactSlice,
    pub with_contract: ImpactSlice,
    pub unaided: ImpactSlice,
    pub steered: ImpactSlice,
    pub ceded: ImpactSlice,
    pub blocked: HashMap<String, u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImpactWindow {
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImpactResponse {
    pub merchant_id: String,
    pub contract_since_ms: i64,
    pub cycle: ImpactWindow,
    pub days_total: u32,
    pub day_secs: u64,
    pub baseline: ImpactWindow,
    pub connectors: Vec<ConnectorImpact>,
    pub baseline_days: Vec<CommitmentDayVolume>,
    pub cycle_days: Vec<CommitmentDayVolume>,
}

pub async fn get_impact(
    MerchantFromPath(merchant): MerchantFromPath,
    Query(query): Query<RunScopedQuery>,
) -> Result<Json<ImpactResponse>, RouteError> {
    let merchant_id = merchant.as_str().to_string();
    let not_active = || {
        RouteError::not_found(format!(
            "no active volume contract for merchant {merchant_id}"
        ))
    };
    let deps = Deps::get().ok_or_else(not_active)?;
    let inputs = deps
        .inputs
        .load(&merchant_id)
        .await
        .ok_or_else(not_active)?;

    let (eliminated, steering): (Vec<String>, Vec<String>) =
        plan_for_run(deps, &inputs, query.run_id.as_deref())
            .await
            .map(|plan| {
                (
                    plan.dropped.iter().map(|d| d.connector.clone()).collect(),
                    plan.needing_steering()
                        .map(|p| p.connector.clone())
                        .collect(),
                )
            })
            .unwrap_or_default();

    let commitments = commitments_for_run(&inputs.commitments, query.run_id.as_deref());
    let first = commitments.first().ok_or_else(not_active)?;
    let cycle_start_ms = commitments
        .iter()
        .map(|c| c.cycle.start_ms)
        .min()
        .unwrap_or(first.cycle.start_ms);
    let cycle_end_ms = commitments
        .iter()
        .map(|c| c.cycle.end_ms)
        .max()
        .unwrap_or(first.cycle.end_ms);
    let day_secs = first.cycle.day_secs;
    let days_total = commitments
        .iter()
        .map(|c| c.cycle.days_total())
        .max()
        .unwrap_or(1);
    let cycle_len_ms = commitments
        .iter()
        .map(|c| c.cycle.span_ms())
        .max()
        .unwrap_or(1)
        .max(1);

    let baseline_end_ms = cycle_start_ms;
    let baseline_start_ms = baseline_end_ms.saturating_sub(cycle_len_ms);

    let query = analytics_query(&inputs, &commitments, 1);
    let impact = read_impact(&inputs, &query).await;
    let (before, during) = (impact.before, impact.during);
    let (baseline_days, cycle_days) = (impact.baseline_days, impact.cycle_days);

    let slice = |payments: u64, volume: f64| ImpactSlice { payments, volume };
    let connectors = commitments
        .iter()
        .map(|commitment| {
            let b = before.iter().find(|t| t.connector == commitment.connector);
            let d = during.iter().find(|t| t.connector == commitment.connector);
            ConnectorImpact {
                connector: commitment.connector.clone(),
                goal: commitment.goal,
                reward: commitment.reward,
                eliminated: eliminated.contains(&commitment.connector),
                steering: steering.contains(&commitment.connector),
                before: b.map(|t| slice(t.payments, t.volume)).unwrap_or_default(),
                with_contract: d.map(|t| slice(t.payments, t.volume)).unwrap_or_default(),
                unaided: d
                    .map(|t| {
                        slice(
                            t.payments.saturating_sub(t.steered_payments),
                            (t.volume - t.steered_volume).max(0.0),
                        )
                    })
                    .unwrap_or_default(),
                steered: d
                    .map(|t| slice(t.steered_payments, t.steered_volume))
                    .unwrap_or_default(),
                ceded: d
                    .map(|t| slice(t.ceded_payments, t.ceded_volume))
                    .unwrap_or_default(),
                blocked: d.map(|t| t.blocked.clone()).unwrap_or_default(),
            }
        })
        .collect();

    Ok(Json(ImpactResponse {
        merchant_id,
        contract_since_ms: inputs.contract_anchor_ms,
        cycle: ImpactWindow {
            start_ms: cycle_start_ms,
            end_ms: cycle_end_ms,
        },
        days_total,
        day_secs,
        baseline: ImpactWindow {
            start_ms: baseline_start_ms,
            end_ms: baseline_end_ms,
        },
        connectors,
        baseline_days,
        cycle_days,
    }))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SamplesResponse {
    pub merchant_id: String,
    pub samples: Vec<crate::config::SampleScenario>,
}

pub async fn get_samples(
    MerchantFromPath(merchant): MerchantFromPath,
) -> Result<Json<SamplesResponse>, RouteError> {
    let merchant_id = merchant.as_str().to_string();
    let samples = Deps::get()
        .map(|deps| {
            deps.config
                .samples
                .iter()
                .filter(|sample| {
                    crate::euclid::volume_contract::validate_volume_contract_config(
                        &sample.contract,
                        deps.config
                            .allow_test_cycles
                            .then(|| deps.config.test_day_secs()),
                    )
                    .is_empty()
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    Ok(Json(SamplesResponse {
        merchant_id,
        samples,
    }))
}
