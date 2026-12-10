//! Why approval dropped during an incident: the smallest slice of payments that holds the drop.

use std::collections::{BTreeMap, BTreeSet};

use clickhouse::Row;
use serde::Deserialize;

use crate::analytics::models::{
    AnalyticsIncidentExplanation, AnalyticsQuery, ExplanationAttribute, ExplanationCondition,
    ExplanationImpact, ExplanationKind, ExplanationValue, RoutingReaction, TimelineDimension,
    TimelineValueImpact,
};
use crate::error::ApiError;

use super::super::query::{BoundQueryBuilder, FilterClause, OrderClause};
use super::incident_impact::{costs, ImpactQuery};
use super::transaction_timeline::{StoryQuery, StoryScope};
use significance::failure_tail;

/// The payment attributes an explanation can be made of, in the order the cube query selects them.
pub const ATTRIBUTES: [TimelineDimension; 7] = [
    TimelineDimension::Connector,
    TimelineDimension::PaymentMethod,
    TimelineDimension::PaymentMethodType,
    TimelineDimension::CardNetwork,
    TimelineDimension::Currency,
    TimelineDimension::Country,
    TimelineDimension::AuthType,
];
const ATTRIBUTE_COUNT: usize = ATTRIBUTES.len();

/// Chance below which a slice's failures count as degraded (the transaction story uses the same).
pub(crate) const MAX_CHANCE: f64 = 0.001;
/// Share of the slice's excess a value must hold when its siblings are too thin to judge.
const KEEP_SHARE: f64 = 0.8;
/// Pseudo-outcomes at the parent's rate blended into a slice's baseline, for thin history.
const PRIOR_OUTCOMES: f64 = 20.0;
/// Outcomes the baseline needs before any rate is trusted.
const MIN_BASELINE_OUTCOMES: u64 = 30;
/// Outcomes a value needs in the window before it is called degraded or healthy.
const MIN_JUDGE_OUTCOMES: u64 = 10;
/// The baseline is the period before the incident: this many times its length, within bounds.
const BASELINE_MULTIPLE: i64 = 4;
const BASELINE_MIN_MS: i64 = 60 * 60 * 1000;
const BASELINE_MAX_MS: i64 = 24 * 60 * 60 * 1000;
const CUBE_ROW_LIMIT: u64 = 50_000;
const REASON_ROW_LIMIT: u64 = 200;
const MINUTE_ROW_LIMIT: u64 = 50_000;
const MINUTE_MS: i64 = 60_000;
/// A connector carrying less of the traffic than this before the incident had nothing to move.
const MIN_ROUTED_SHARE: f64 = 0.05;

/// An attribute (index into [`ATTRIBUTES`]) fixed to one value.
type Condition = (usize, String);

/// The column alias an attribute takes in the per-payment fragment (`connector` is computed there).
pub(crate) const fn alias(attribute: TimelineDimension) -> &'static str {
    match attribute {
        TimelineDimension::Connector => "connector",
        TimelineDimension::PaymentMethod => "a_payment_method",
        TimelineDimension::PaymentMethodType => "a_payment_method_type",
        TimelineDimension::CardNetwork => "a_card_network",
        TimelineDimension::Currency => "a_currency",
        TimelineDimension::Country => "a_country",
        TimelineDimension::AuthType => "a_auth_type",
        TimelineDimension::SrDimension => "a_sr_dimension",
    }
}

/// Every attribute but the connector (which the fragment always selects), with its alias.
pub(crate) fn fragment_columns() -> Vec<(&'static str, &'static str)> {
    ATTRIBUTES
        .iter()
        .filter(|attribute| **attribute != TimelineDimension::Connector)
        .map(|attribute| (attribute.column(), alias(*attribute)))
        .collect()
}

/// The period an incident is compared with: the stretch just before it.
pub fn baseline_window(start_ms: i64, end_ms: i64) -> (i64, i64) {
    let length = end_ms.saturating_sub(start_ms).max(1);
    let span = length
        .saturating_mul(BASELINE_MULTIPLE)
        .clamp(BASELINE_MIN_MS, BASELINE_MAX_MS);
    (start_ms.saturating_sub(span), start_ms)
}

// ---------------------------------------------------------------------------------------------
// Queries
// ---------------------------------------------------------------------------------------------

/// Settled outcomes per attribute combination; fields follow the SELECT order.
#[derive(Debug, Clone, Deserialize, Row)]
struct CubeRow {
    incident: u8,
    connector: String,
    a_payment_method: String,
    a_payment_method_type: String,
    a_card_network: String,
    a_currency: String,
    a_country: String,
    a_auth_type: String,
    success: u64,
    failure: u64,
}

/// Outcomes of the incident and its baseline, per combination of every attribute.
struct CubeQuery;

impl StoryQuery for CubeQuery {
    type Row = CubeRow;

    fn build(&self, scope: &StoryScope<'_>) -> BoundQueryBuilder {
        let fragment = scope.with_baseline().payments(&fragment_columns(), false);
        let mut builder = BoundQueryBuilder::from_fragment(fragment);
        builder.add_select(scope.incident_flag());
        builder.extend_selects(
            ATTRIBUTES
                .iter()
                .map(|attribute| alias(*attribute).to_string()),
        );
        // A reversed failure counts -1, so only a whole combination's sum is a count.
        builder.extend_selects([
            "toUInt64(greatest(sum(n_success), 0)) AS success".to_string(),
            "toUInt64(greatest(sum(n_failure), 0)) AS failure".to_string(),
        ]);
        builder.add_filter(FilterClause::raw("n_success != 0 OR n_failure != 0"));
        builder.add_group_by("incident");
        builder.extend_group_bys(ATTRIBUTES.iter().map(|attribute| alias(*attribute)));
        builder.set_limit(Some(CUBE_ROW_LIMIT));
        builder
    }
}

#[derive(Debug, Clone, Deserialize, Row)]
struct ReasonRow {
    incident: u8,
    reason: String,
    count: u64,
}

/// Failure reasons of one slice, in the incident and its baseline.
struct ReasonsQuery<'a> {
    slice: &'a [Condition],
}

impl StoryQuery for ReasonsQuery<'_> {
    type Row = ReasonRow;

    fn build(&self, scope: &StoryScope<'_>) -> BoundQueryBuilder {
        let fragment = scope.with_baseline().payments(&fragment_columns(), false);
        let mut builder = BoundQueryBuilder::from_fragment(fragment);
        builder.extend_selects([
            scope.incident_flag(),
            "outcome_reason AS reason".to_string(),
            "count() AS count".to_string(),
        ]);
        builder.add_filter(FilterClause::raw("n_failure > 0"));
        builder.add_filter(FilterClause::raw("outcome_reason != ''"));
        for (index, value) in self.slice {
            builder.add_filter(FilterClause::eq(alias(ATTRIBUTES[*index]), value.clone()));
        }
        builder.extend_group_bys(["incident", "reason"]);
        builder.add_order_by(OrderClause::desc("count"));
        builder.set_limit(Some(REASON_ROW_LIMIT));
        builder
    }
}

impl ReasonsQuery<'_> {
    /// The failure reason that grew most in the window against its share of failures before it.
    fn rising_reason(rows: &[ReasonRow]) -> Option<String> {
        let mut now: BTreeMap<&str, f64> = BTreeMap::new();
        let mut before: BTreeMap<&str, f64> = BTreeMap::new();
        for row in rows {
            let counts = if row.incident == 1 {
                &mut now
            } else {
                &mut before
            };
            *counts.entry(row.reason.as_str()).or_default() += row.count as f64;
        }
        let now_total: f64 = now.values().sum();
        let before_total: f64 = before.values().sum();
        now.iter()
            .map(|(reason, count)| {
                let usual_share = if before_total > 0.0 {
                    before.get(reason).copied().unwrap_or(0.0) / before_total
                } else {
                    0.0
                };
                (*reason, count - now_total * usual_share)
            })
            .max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| b.0.cmp(a.0)))
            .map(|(reason, _)| reason.to_string())
    }
}

#[derive(Debug, Clone, Deserialize, Row)]
struct MinuteRow {
    minute_ms: i64,
    connector: String,
    decided: u64,
    success: i64,
    failure: i64,
}

/// Decisions and outcomes per minute and connector, over the incident and its baseline.
struct MinutesQuery;

impl StoryQuery for MinutesQuery {
    type Row = MinuteRow;

    fn build(&self, scope: &StoryScope<'_>) -> BoundQueryBuilder {
        let fragment = scope.with_baseline().payments(&[], false);
        let mut builder = BoundQueryBuilder::from_fragment(fragment);
        builder.extend_selects([
            format!("intDiv(decided_at_ms, {MINUTE_MS}) * {MINUTE_MS} AS minute_ms"),
            "connector".to_string(),
            "sum(n_decided) AS decided".to_string(),
            "sum(n_success) AS success".to_string(),
            "sum(n_failure) AS failure".to_string(),
        ]);
        builder.extend_group_bys(["minute_ms", "connector"]);
        builder.add_order_by(OrderClause::asc("minute_ms"));
        builder.set_limit(Some(MINUTE_ROW_LIMIT));
        builder
    }
}

/// How routing moved traffic off `connector` once it started failing in the incident from `start_ms`.
fn routing_reaction(rows: &[MinuteRow], connector: &str, start_ms: i64) -> Option<RoutingReaction> {
    let on = |row: &&MinuteRow| row.connector == connector;
    let before = |row: &&MinuteRow| row.minute_ms < start_ms;
    let decided =
        |rows: &mut dyn Iterator<Item = &MinuteRow>| -> u64 { rows.map(|row| row.decided).sum() };
    let outcomes = |rows: &mut dyn Iterator<Item = &MinuteRow>| {
        rows.fold(Outcomes::default(), |mut total, row| {
            total.add(Outcomes {
                success: row.success.max(0) as u64,
                failure: row.failure.max(0) as u64,
            });
            total
        })
    };
    let all_before = decided(&mut rows.iter().filter(before));
    let share_before =
        decided(&mut rows.iter().filter(before).filter(on)) as f64 / all_before.max(1) as f64;
    if share_before < MIN_ROUTED_SHARE {
        return None;
    }

    // Onset: the first minute the connector failed at least halfway from its usual rate to the incident's.
    let fail_rate = |outcomes: Outcomes| outcomes.failure as f64 / outcomes.total().max(1) as f64;
    let usual = fail_rate(outcomes(&mut rows.iter().filter(before).filter(on)));
    let during = fail_rate(outcomes(
        &mut rows.iter().filter(|row| !before(row)).filter(on),
    ));
    let halfway = (usual + during) / 2.0;
    let mut minutes: BTreeMap<i64, (u64, u64, Outcomes)> = BTreeMap::new();
    for row in rows.iter().filter(|row| !before(row)) {
        let minute = minutes.entry(row.minute_ms).or_default();
        minute.1 += row.decided;
        if row.connector == connector {
            minute.0 += row.decided;
            minute.2 = outcomes(&mut std::iter::once(row));
        }
    }
    let onset_ms = minutes
        .iter()
        .find(|(_, (_, _, own))| own.failure > 0 && fail_rate(*own) >= halfway)
        .map_or(start_ms - start_ms.rem_euclid(MINUTE_MS), |(minute, _)| {
            *minute
        });
    let reacted_ms = minutes
        .range(onset_ms..)
        .find(|(_, (on, all, _))| *all > 0 && (*on as f64 / *all as f64) <= share_before / 2.0)
        .map(|(minute, _)| *minute);

    // Where the traffic went from then on.
    let from = reacted_ms.unwrap_or(onset_ms);
    let mut after: BTreeMap<&str, u64> = BTreeMap::new();
    for row in rows.iter().filter(|row| row.minute_ms >= from) {
        *after.entry(row.connector.as_str()).or_default() += row.decided;
    }
    let all_after = after.values().sum::<u64>().max(1) as f64;
    let moved_to = after
        .iter()
        .filter(|(name, _)| **name != connector)
        .max_by_key(|(_, count)| **count);
    Some(RoutingReaction {
        connector: connector.to_string(),
        onset_ms,
        share_before: share_before * 100.0,
        share_after: after.get(connector).copied().unwrap_or(0) as f64 * 100.0 / all_after,
        reacted_in_ms: reacted_ms.map(|minute| minute + MINUTE_MS - onset_ms),
        moved_to: moved_to.map(|(name, _)| (*name).to_string()),
        moved_to_share: moved_to.map_or(0.0, |(_, count)| *count as f64 * 100.0 / all_after),
    })
}

/// Explains the drop in `window` against its baseline, its cost shared over `split`'s values.
pub async fn load(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    sr_dimension: Option<&str>,
    window: (i64, i64),
    split: Option<TimelineDimension>,
) -> Result<AnalyticsIncidentExplanation, ApiError> {
    let scope = StoryScope {
        query,
        sr_dimension,
        window,
    };
    let analysis = Cube::from_rows(CubeQuery.fetch(client, &scope).await?).analyse();

    let mut found = Found::default();
    if matches!(
        analysis.kind,
        ExplanationKind::Concentrated | ExplanationKind::Everywhere
    ) {
        let connector = analysis
            .slice
            .iter()
            .find(|(index, _)| ATTRIBUTES[*index] == TimelineDimension::Connector)
            .map(|(_, value)| value.as_str());
        let reasons = ReasonsQuery {
            slice: &analysis.slice,
        };
        let impact = ImpactQuery {
            slice: &analysis.slice,
            split,
        };
        let minutes = async {
            match connector {
                Some(_) => MinutesQuery.fetch(client, &scope).await,
                None => Ok(Vec::new()),
            }
        };
        let (reasons, impact, minutes) = futures::try_join!(
            reasons.fetch(client, &scope),
            impact.fetch(client, &scope),
            minutes
        )?;
        (found.impact, found.impact_by_value) = costs(&impact, split.is_some());
        found.top_reason = ReasonsQuery::rising_reason(&reasons);
        found.routing =
            connector.and_then(|connector| routing_reaction(&minutes, connector, window.0));
    }

    Ok(analysis.into_response(
        query.merchant_id.clone(),
        window,
        baseline_window(window.0, window.1),
        split,
        found,
    ))
}

/// What the explanation found beyond the slice: its cost, rising reason and routing's reaction.
#[derive(Default)]
struct Found {
    top_reason: Option<String>,
    impact: Vec<ExplanationImpact>,
    impact_by_value: Vec<TimelineValueImpact>,
    routing: Option<RoutingReaction>,
}

// ---------------------------------------------------------------------------------------------
// Outcomes and their judgement
// ---------------------------------------------------------------------------------------------

/// Settled outcomes of a group of payments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Outcomes {
    pub success: u64,
    pub failure: u64,
}

impl Outcomes {
    pub(crate) fn total(self) -> u64 {
        self.success + self.failure
    }

    fn add(&mut self, other: Self) {
        self.success += other.success;
        self.failure += other.failure;
    }

    /// Baseline failure rate shrunk toward `prior`, so thin history isn't judged on a few payments.
    pub(crate) fn usual_fail_rate(self, prior: f64) -> f64 {
        (self.failure as f64 + PRIOR_OUTCOMES * prior) / (self.total() as f64 + PRIOR_OUTCOMES)
    }
}

impl std::ops::Sub for Outcomes {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self {
            success: self.success - other.success,
            failure: self.failure - other.failure,
        }
    }
}

/// A group's incident outcomes against its usual failure rate.
#[derive(Debug, Clone, Copy)]
struct Assessment {
    incident: Outcomes,
    usual_fail: f64,
    /// Failures beyond what the usual rate predicts.
    excess: f64,
    /// Failures this high would happen by chance less than [`MAX_CHANCE`] of the time.
    significant: bool,
}

impl Assessment {
    /// Judges against the baseline's rate shrunk toward `prior`, counting the baseline's own noise too.
    fn of(incident: Outcomes, baseline: Outcomes, prior: f64) -> Self {
        let usual_fail = baseline.usual_fail_rate(prior);
        let total = incident.total();
        let excess = incident.failure as f64 - total as f64 * usual_fail;
        // Scaling by n_b / (n_i + n_b) adds the baseline's noise; thin history uses the prior as is.
        let history = baseline.total() as f64 + PRIOR_OUTCOMES;
        let scale = if baseline.total() >= MIN_BASELINE_OUTCOMES {
            history / (total as f64 + history)
        } else {
            1.0
        };
        let scaled = |count: u64| (count as f64 * scale).round() as u64;
        Self {
            incident,
            usual_fail,
            excess,
            significant: total > 0
                && excess > 0.0
                && failure_tail(scaled(incident.failure), scaled(total), usual_fail) < MAX_CHANCE,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The cube and its analysis
// ---------------------------------------------------------------------------------------------

/// One attribute combination: its values (indexed like [`ATTRIBUTES`]) and outcomes per period.
#[derive(Debug, Clone)]
pub struct Cell {
    pub values: [String; ATTRIBUTE_COUNT],
    pub incident: Outcomes,
    pub baseline: Outcomes,
}

impl Cell {
    fn matches(&self, slice: &[Condition]) -> bool {
        slice
            .iter()
            .all(|(index, value)| self.values[*index] == *value)
    }
}

/// Every attribute combination's outcomes, in the incident and its baseline.
pub struct Cube {
    cells: Vec<Cell>,
}

/// How the values of one attribute fared: degraded beyond chance, or not, with their numbers.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Verdicts {
    pub degraded: Vec<String>,
    pub healthy: Vec<String>,
    /// `(value, outcomes, usual failure rate, degraded)` for every judged value, worst first.
    values: Vec<(String, Outcomes, f64, bool)>,
}

#[derive(Debug, Clone)]
pub struct Analysis {
    pub kind: ExplanationKind,
    pub slice: Vec<Condition>,
    pub incident: Outcomes,
    pub usual_fail: Option<f64>,
    pub share_of_drop: Option<f64>,
    /// Attributes outside the slice, by index: values that degraded and those that did not.
    pub spread: Vec<(usize, Verdicts)>,
    /// Attributes in the slice, by index: how their other values did.
    pub siblings: Vec<(usize, Verdicts)>,
    pub confounded: Vec<Condition>,
}

impl Cube {
    fn from_rows(rows: Vec<CubeRow>) -> Self {
        let mut cells: BTreeMap<[String; ATTRIBUTE_COUNT], Cell> = BTreeMap::new();
        for row in rows {
            let values = [
                row.connector,
                row.a_payment_method,
                row.a_payment_method_type,
                row.a_card_network,
                row.a_currency,
                row.a_country,
                row.a_auth_type,
            ];
            let cell = cells.entry(values.clone()).or_insert_with(|| Cell {
                values,
                incident: Outcomes::default(),
                baseline: Outcomes::default(),
            });
            let outcomes = Outcomes {
                success: row.success,
                failure: row.failure,
            };
            if row.incident == 1 {
                cell.incident.add(outcomes);
            } else {
                cell.baseline.add(outcomes);
            }
        }
        Self {
            cells: cells.into_values().collect(),
        }
    }

    /// Incident and baseline outcomes of the payments in `slice`.
    fn totals(&self, slice: &[Condition]) -> (Outcomes, Outcomes) {
        let mut incident = Outcomes::default();
        let mut baseline = Outcomes::default();
        for cell in self.cells.iter().filter(|cell| cell.matches(slice)) {
            incident.add(cell.incident);
            baseline.add(cell.baseline);
        }
        (incident, baseline)
    }

    /// The slice's incident against its own baseline, shrunk toward `prior`.
    fn assess(&self, slice: &[Condition], prior: f64) -> Assessment {
        let (incident, baseline) = self.totals(slice);
        Assessment::of(incident, baseline, prior)
    }

    /// The values attribute `index` takes among the slice's payments in the window.
    fn values_of(&self, slice: &[Condition], index: usize) -> BTreeSet<String> {
        self.cells
            .iter()
            .filter(|cell| cell.incident.total() > 0 && cell.matches(slice))
            .map(|cell| cell.values[index].clone())
            .collect()
    }

    /// Each `(value, slice)` judged against `prior`, skipping values too thin to call.
    fn verdicts(
        &self,
        slices: impl Iterator<Item = (String, Vec<Condition>)>,
        prior: f64,
    ) -> Verdicts {
        let mut verdicts = Verdicts::default();
        for (value, slice) in slices {
            let assessment = self.assess(&slice, prior);
            if assessment.incident.total() < MIN_JUDGE_OUTCOMES {
                continue;
            }
            if assessment.significant {
                verdicts.degraded.push(value.clone());
            } else {
                verdicts.healthy.push(value.clone());
            }
            verdicts.values.push((
                value,
                assessment.incident,
                assessment.usual_fail,
                assessment.significant,
            ));
        }
        let approval =
            |outcomes: &Outcomes| outcomes.success as f64 / outcomes.total().max(1) as f64;
        verdicts
            .values
            .sort_by(|a, b| approval(&a.1).total_cmp(&approval(&b.1)));
        verdicts
    }

    /// Smallest slice holding the excess failures, searched even without a merchant-wide drop.
    pub fn analyse(&self) -> Analysis {
        let (incident, baseline) = self.totals(&[]);
        if incident.total() == 0 || baseline.total() < MIN_BASELINE_OUTCOMES {
            return Analysis::plain(ExplanationKind::InsufficientData, incident, None);
        }
        let usual = baseline.failure as f64 / baseline.total() as f64;
        let root = Assessment::of(incident, baseline, usual);

        // Drill down: add the condition that holds the most excess failures while the attribute's
        // other values stay healthy, until no condition narrows it further.
        let mut slice: Vec<Condition> = Vec::new();
        let mut node = root;
        loop {
            let mut best: Option<(Condition, Assessment)> = None;
            for index in 0..ATTRIBUTE_COUNT {
                if slice.iter().any(|(used, _)| *used == index) {
                    continue;
                }
                let values = self.values_of(&slice, index);
                if values.len() < 2 {
                    continue;
                }
                for value in values {
                    let narrower = [slice.as_slice(), &[(index, value.clone())]].concat();
                    let candidate = self.assess(&narrower, node.usual_fail);
                    if !candidate.significant {
                        continue;
                    }
                    // The attribute's other values under the same conditions.
                    let (slice_incident, slice_baseline) = self.totals(&slice);
                    let (value_incident, value_baseline) = self.totals(&narrower);
                    let rest = Assessment::of(
                        slice_incident - value_incident,
                        slice_baseline - value_baseline,
                        node.usual_fail,
                    );
                    let concentrated = if rest.incident.total() >= MIN_JUDGE_OUTCOMES {
                        !rest.significant
                    } else {
                        candidate.excess >= KEEP_SHARE * node.excess
                    };
                    let better = best
                        .as_ref()
                        .is_none_or(|(_, current)| candidate.excess > current.excess);
                    if concentrated && better {
                        best = Some(((index, value), candidate));
                    }
                }
            }
            match best {
                Some((condition, candidate)) => {
                    slice.push(condition);
                    node = candidate;
                }
                None => break,
            }
        }

        // A condition the rest of the slice already implies narrows nothing: drop it.
        while let Some(position) = slice.iter().enumerate().position(|(position, (index, _))| {
            let rest = without(&slice, position);
            !rest.is_empty() && self.values_of(&rest, *index).len() == 1
        }) {
            slice.remove(position);
            let prior = if slice.is_empty() {
                usual
            } else {
                node.usual_fail
            };
            node = self.assess(&slice, prior);
        }

        let kind = match (slice.is_empty(), root.significant) {
            (false, _) => ExplanationKind::Concentrated,
            (true, true) => ExplanationKind::Everywhere,
            (true, false) => {
                return Analysis::plain(ExplanationKind::NoDrop, incident, Some(usual))
            }
        };
        let in_slice = |index: usize| slice.iter().any(|(used, _)| *used == index);

        // How far the drop spreads: per attribute outside the slice, its degraded and healthy values.
        let spread = (0..ATTRIBUTE_COUNT)
            .filter(|index| !in_slice(*index))
            .filter_map(|index| {
                let values = self.values_of(&slice, index);
                let verdicts = self.verdicts(
                    values.into_iter().map(|value| {
                        let narrower = [slice.as_slice(), &[(index, value.clone())]].concat();
                        (value, narrower)
                    }),
                    node.usual_fail,
                );
                let judged = verdicts.degraded.len() + verdicts.healthy.len();
                (!verdicts.degraded.is_empty() && judged >= 2).then_some((index, verdicts))
            })
            .collect();

        // How the slice's own attributes' other values did (e.g. the networks that stayed healthy).
        let siblings = slice
            .iter()
            .enumerate()
            .filter_map(|(position, (index, own))| {
                let rest = without(&slice, position);
                let prior = self.assess(&rest, usual).usual_fail;
                let others = self
                    .values_of(&rest, *index)
                    .into_iter()
                    .filter(|value| value != own)
                    .map(|value| {
                        let narrower = [rest.as_slice(), &[(*index, value.clone())]].concat();
                        (value, narrower)
                    });
                let verdicts = self.verdicts(others, prior);
                (!verdicts.degraded.is_empty() || !verdicts.healthy.is_empty())
                    .then_some((*index, verdicts))
            })
            .collect();

        // Only the connector is chosen by routing; other attributes come with the payment. A
        // slice whose payments all went to one of several connectors can't be told apart from it.
        let confounded = if slice.is_empty() {
            Vec::new()
        } else {
            (0..ATTRIBUTE_COUNT)
                .filter(|index| {
                    !in_slice(*index) && ATTRIBUTES[*index] == TimelineDimension::Connector
                })
                .filter_map(|index| {
                    let inside = self.values_of(&slice, index);
                    let everywhere = self.values_of(&[], index);
                    match (inside.len(), everywhere.len()) {
                        (1, n) if n >= 2 => inside.into_iter().next().map(|value| (index, value)),
                        _ => None,
                    }
                })
                .collect()
        };

        Analysis {
            kind,
            incident: node.incident,
            usual_fail: Some(node.usual_fail),
            // Without a merchant-wide drop, the slice holds all of what there is.
            share_of_drop: Some(if root.excess > 0.0 {
                (node.excess / root.excess).clamp(0.0, 1.0)
            } else {
                1.0
            }),
            slice,
            spread,
            siblings,
            confounded,
        }
    }
}

/// `slice` without the condition at `position`.
fn without(slice: &[Condition], position: usize) -> Vec<Condition> {
    let mut wider = slice.to_vec();
    wider.remove(position);
    wider
}

impl Analysis {
    fn plain(kind: ExplanationKind, incident: Outcomes, usual_fail: Option<f64>) -> Self {
        Self {
            kind,
            slice: Vec::new(),
            incident,
            usual_fail,
            share_of_drop: None,
            spread: Vec::new(),
            siblings: Vec::new(),
            confounded: Vec::new(),
        }
    }

    fn into_response(
        self,
        merchant_id: String,
        (start_ms, end_ms): (i64, i64),
        (baseline_start_ms, baseline_end_ms): (i64, i64),
        split: Option<TimelineDimension>,
        found: Found,
    ) -> AnalyticsIncidentExplanation {
        let condition = |(index, value): Condition| ExplanationCondition {
            attribute: ATTRIBUTES[index],
            value,
        };
        let attribute = |(index, verdicts): (usize, Verdicts)| ExplanationAttribute {
            attribute: ATTRIBUTES[index],
            degraded: verdicts.degraded,
            healthy: verdicts.healthy,
            values: verdicts
                .values
                .into_iter()
                .map(|(value, outcomes, usual_fail, degraded)| ExplanationValue {
                    value,
                    payments: outcomes.total(),
                    approval: outcomes.success as f64 * 100.0 / outcomes.total().max(1) as f64,
                    usual_approval: (1.0 - usual_fail) * 100.0,
                    degraded,
                })
                .collect(),
        };
        let total = self.incident.total();
        AnalyticsIncidentExplanation {
            merchant_id,
            start_ms,
            end_ms,
            baseline_start_ms,
            baseline_end_ms,
            kind: self.kind,
            slice: self.slice.into_iter().map(condition).collect(),
            payments: total,
            approval: (total > 0).then(|| self.incident.success as f64 * 100.0 / total as f64),
            usual_approval: self.usual_fail.map(|rate| (1.0 - rate) * 100.0),
            share_of_drop: self.share_of_drop,
            spread: self.spread.into_iter().map(attribute).collect(),
            siblings: self.siblings.into_iter().map(attribute).collect(),
            confounded: self.confounded.into_iter().map(condition).collect(),
            top_reason: found.top_reason,
            routing: found.routing,
            impact: found.impact,
            split,
            impact_by_value: found.impact_by_value,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Significance: is this many failures more than chance?
// ---------------------------------------------------------------------------------------------

pub(crate) mod significance {
    /// P(at least `failures` failures in `total` payments) when each fails with `rate`.
    pub(crate) fn failure_tail(failures: u64, total: u64, rate: f64) -> f64 {
        if failures == 0 {
            return 1.0;
        }
        let rate = rate.clamp(1e-6, 1.0 - 1e-6);
        if total > 300 {
            // Normal approximation with continuity correction: the bell curve's area beyond z.
            let mean = total as f64 * rate;
            let sd = (total as f64 * rate * (1.0 - rate)).sqrt();
            let z = (failures as f64 - 0.5 - mean) / sd;
            return 0.5 * erfc(z / std::f64::consts::SQRT_2);
        }
        // Exact binomial tail, summed in log space so small rates don't underflow.
        let ratio = (rate / (1.0 - rate)).ln();
        let mut log_term = total as f64 * (1.0 - rate).ln(); // P(X = 0)
        let mut tail_logs = Vec::new();
        for k in 0..=total {
            if k >= failures {
                tail_logs.push(log_term);
            }
            if k < total {
                log_term += ((total - k) as f64).ln() - ((k + 1) as f64).ln() + ratio;
            }
        }
        let peak = tail_logs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let sum: f64 = tail_logs.iter().map(|log| (log - peak).exp()).sum();
        (peak + sum.ln()).exp().min(1.0)
    }

    /// Complementary error function (Abramowitz–Stegun 7.1.26), ample for a significance cut-off.
    fn erfc(x: f64) -> f64 {
        let t = 1.0 / (1.0 + 0.5 * x.abs());
        let y = t
            * (-x * x - 1.265_512_23
                + t * (1.000_023_68
                    + t * (0.374_091_96
                        + t * (0.096_784_18
                            + t * (-0.186_288_06
                                + t * (0.278_868_07
                                    + t * (-1.135_203_98
                                        + t * (1.488_515_87
                                            + t * (-0.822_152_23 + t * 0.170_872_77)))))))))
                .exp();
        if x >= 0.0 {
            y
        } else {
            2.0 - y
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_tail_matches_reference_values() {
        // Exact binomial path (<= 300 payments): P(X >= 5), X ~ Bin(10, 0.1).
        assert!((failure_tail(5, 10, 0.1) - 0.001_634_94).abs() < 1e-7);
        // Normal-approximation path (> 300 payments), against scipy-grade erfc.
        assert!((failure_tail(55, 1000, 0.05) - 0.256_901).abs() < 1e-5);
        assert!(failure_tail(100, 1000, 0.05) < MAX_CHANCE);
        assert_eq!(failure_tail(0, 10, 0.1), 1.0);
    }

    #[test]
    fn drop_on_one_network_is_concentrated_there() {
        let cell = |network: &str, incident_failures: u64| Cell {
            values: ["stripe", "card", "credit", network, "USD", "US", "no_3ds"].map(String::from),
            incident: Outcomes {
                success: 100 - incident_failures,
                failure: incident_failures,
            },
            baseline: Outcomes {
                success: 90,
                failure: 10,
            },
        };
        let cube = Cube {
            cells: vec![cell("VISA", 50), cell("MASTERCARD", 10)],
        };

        let analysis = cube.analyse();

        assert_eq!(analysis.kind, ExplanationKind::Concentrated);
        assert_eq!(analysis.slice, vec![(3, "VISA".to_string())]);
    }

    #[test]
    fn a_connector_routing_moved_away_from_is_blamed_not_the_traffic_shift() {
        // Checkout fails all 10 payments routing still sends it; worldpay works as usual.
        let cell = |connector: &str, incident: (u64, u64), baseline: (u64, u64)| Cell {
            values: [connector, "card", "credit", "VISA", "USD", "US", "no_3ds"].map(String::from),
            incident: Outcomes {
                success: incident.0,
                failure: incident.1,
            },
            baseline: Outcomes {
                success: baseline.0,
                failure: baseline.1,
            },
        };
        let cube = Cube {
            cells: vec![
                cell("checkout", (0, 10), (570, 30)),
                cell("worldpay", (808, 142), (340, 60)),
            ],
        };

        let analysis = cube.analyse();

        assert_eq!(analysis.kind, ExplanationKind::Concentrated);
        assert_eq!(analysis.slice, vec![(0, "checkout".to_string())]);

        // Live stripe outage with a 2-minute baseline: adyen at 91% vs a lucky 95% is noise.
        let cube = Cube {
            cells: vec![
                cell("stripe", (49, 68), (204, 15)),
                cell("adyen", (711, 68), (329, 17)),
            ],
        };

        let analysis = cube.analyse();

        assert_eq!(analysis.kind, ExplanationKind::Concentrated);
        assert_eq!(analysis.slice, vec![(0, "stripe".to_string())]);

        // A connector routing only started using in the incident: no history, judged on the prior.
        let cube = Cube {
            cells: vec![
                cell("adyen", (2_820, 180), (2_820, 180)),
                cell("newpsp", (750, 250), (0, 0)),
            ],
        };

        let analysis = cube.analyse();

        assert_eq!(analysis.kind, ExplanationKind::Concentrated);
        assert_eq!(analysis.slice, vec![(0, "newpsp".to_string())]);
    }

    #[test]
    fn routing_reaction_times_the_move_off_a_failing_connector() {
        let minute = |at: i64, connector: &str, decided: u64, failure: i64| MinuteRow {
            minute_ms: at * MINUTE_MS,
            connector: connector.to_string(),
            decided,
            success: decided as i64 - failure,
            failure,
        };
        // Checkout has 60% until it fails at minute 10; routing halves its share in minute 11.
        let mut rows = Vec::new();
        for at in 0..10 {
            rows.extend([minute(at, "checkout", 6, 0), minute(at, "worldpay", 4, 0)]);
        }
        rows.extend([minute(10, "checkout", 6, 6), minute(10, "worldpay", 4, 0)]);
        rows.extend([minute(11, "checkout", 2, 2), minute(11, "worldpay", 8, 0)]);
        for at in 12..20 {
            rows.extend([minute(at, "checkout", 1, 1), minute(at, "worldpay", 19, 1)]);
        }

        let reaction =
            routing_reaction(&rows, "checkout", 5 * MINUTE_MS).expect("checkout carried traffic");

        assert_eq!(reaction.onset_ms, 10 * MINUTE_MS);
        assert_eq!(reaction.reacted_in_ms, Some(2 * MINUTE_MS));
        assert_eq!(reaction.moved_to.as_deref(), Some("worldpay"));
        assert!((reaction.share_before - 60.0).abs() < 1e-9);
        assert!(reaction.share_after < 10.0);
    }
}
