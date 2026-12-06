//! Why approval dropped during an incident: the smallest slice of payments that holds the drop.

use std::collections::{BTreeMap, BTreeSet};

use clickhouse::Row;
use serde::Deserialize;

use crate::analytics::models::{
    AnalyticsIncidentExplanation, AnalyticsQuery, ExplanationAttribute, ExplanationCondition,
    ExplanationImpact, ExplanationKind, ExplanationMix, ExplanationValue, TimelineDimension,
};
use crate::error::ApiError;

use super::super::common::fetch_all;
use super::super::query::{BoundQueryBuilder, FilterClause, OrderClause};
use super::transaction_timeline::{outcome_expr, payments_fragment};

/// The payment attributes an explanation can be made of, in the order the cube query selects them.
pub const ATTRIBUTES: [TimelineDimension; 8] = [
    TimelineDimension::Connector,
    TimelineDimension::PaymentMethod,
    TimelineDimension::PaymentMethodType,
    TimelineDimension::CardNetwork,
    TimelineDimension::CardIsIn,
    TimelineDimension::Currency,
    TimelineDimension::Country,
    TimelineDimension::AuthType,
];
const ATTRIBUTE_COUNT: usize = ATTRIBUTES.len();

/// Chance below which a slice's failures count as degraded (the transaction story uses the same).
const MAX_CHANCE: f64 = 0.001;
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

/// The column alias an attribute takes in the per-payment fragment (`connector` is computed there).
pub(crate) const fn alias(attribute: TimelineDimension) -> &'static str {
    match attribute {
        TimelineDimension::Connector => "connector",
        TimelineDimension::PaymentMethod => "a_payment_method",
        TimelineDimension::PaymentMethodType => "a_payment_method_type",
        TimelineDimension::CardNetwork => "a_card_network",
        TimelineDimension::CardIsIn => "a_card_is_in",
        TimelineDimension::Currency => "a_currency",
        TimelineDimension::Country => "a_country",
        TimelineDimension::AuthType => "a_auth_type",
        TimelineDimension::SrDimension => "a_sr_dimension",
    }
}

/// The period an incident is compared with: the stretch just before it.
pub fn baseline_window(start_ms: i64, end_ms: i64) -> (i64, i64) {
    let length = end_ms.saturating_sub(start_ms).max(1);
    let span = length
        .saturating_mul(BASELINE_MULTIPLE)
        .clamp(BASELINE_MIN_MS, BASELINE_MAX_MS);
    (start_ms.saturating_sub(span), start_ms)
}

/// Settled outcomes per attribute combination; fields follow the SELECT order.
#[derive(Debug, Clone, Deserialize, Row)]
struct CubeRow {
    incident: u8,
    connector: String,
    a_payment_method: String,
    a_payment_method_type: String,
    a_card_network: String,
    a_card_is_in: String,
    a_currency: String,
    a_country: String,
    a_auth_type: String,
    success: u64,
    failure: u64,
}

#[derive(Debug, Clone, Deserialize, Row)]
struct ReasonRow {
    incident: u8,
    reason: String,
    count: u64,
}

pub(crate) fn fragment_columns() -> Vec<(&'static str, &'static str)> {
    ATTRIBUTES
        .iter()
        .filter(|attribute| **attribute != TimelineDimension::Connector)
        .map(|attribute| (attribute.column(), alias(*attribute)))
        .collect()
}

fn cube_query(
    query: &AnalyticsQuery,
    sr_dimension: Option<&str>,
    (start_ms, end_ms): (i64, i64),
) -> BoundQueryBuilder {
    let (baseline_start_ms, _) = baseline_window(start_ms, end_ms);
    let fragment = payments_fragment(
        query,
        sr_dimension,
        (baseline_start_ms, end_ms),
        &fragment_columns(),
        false,
    );
    let outcome = outcome_expr();
    let mut builder = BoundQueryBuilder::from_fragment(fragment);
    builder.add_select(format!("toUInt8(decided_at_ms >= {start_ms}) AS incident"));
    builder.extend_selects(
        ATTRIBUTES
            .iter()
            .map(|attribute| alias(*attribute).to_string()),
    );
    builder.extend_selects([
        format!("countIf({outcome} = 'success') AS success"),
        format!("countIf({outcome} = 'failure') AS failure"),
    ]);
    builder.add_filter(FilterClause::raw(format!("{outcome} != 'pending'")));
    builder.add_group_by("incident");
    builder.extend_group_bys(ATTRIBUTES.iter().map(|attribute| alias(*attribute)));
    builder.set_limit(Some(CUBE_ROW_LIMIT));
    builder
}

fn reasons_query(
    query: &AnalyticsQuery,
    sr_dimension: Option<&str>,
    (start_ms, end_ms): (i64, i64),
    slice: &[Condition],
) -> BoundQueryBuilder {
    let (baseline_start_ms, _) = baseline_window(start_ms, end_ms);
    let fragment = payments_fragment(
        query,
        sr_dimension,
        (baseline_start_ms, end_ms),
        &fragment_columns(),
        false,
    );
    let mut builder = BoundQueryBuilder::from_fragment(fragment);
    builder.extend_selects([
        format!("toUInt8(decided_at_ms >= {start_ms}) AS incident"),
        "outcome_reason AS reason".to_string(),
        "count() AS count".to_string(),
    ]);
    builder.add_filter(FilterClause::raw(format!("{} = 'failure'", outcome_expr())));
    builder.add_filter(FilterClause::raw("outcome_reason != ''"));
    for (index, value) in slice {
        builder.add_filter(FilterClause::eq(alias(ATTRIBUTES[*index]), value.clone()));
    }
    builder.extend_group_bys(["incident", "reason"]);
    builder.add_order_by(OrderClause::desc("count"));
    builder.set_limit(Some(REASON_ROW_LIMIT));
    builder
}

/// Explain the drop between `window` and the period before it, within the page's filters.
pub async fn load(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    sr_dimension: Option<&str>,
    window: (i64, i64),
) -> Result<AnalyticsIncidentExplanation, ApiError> {
    let client = super::super::guard::spilling_join(client);
    let rows = fetch_all::<CubeRow>(cube_query(query, sr_dimension, window).build(&client)).await?;
    let analysis = analyse(&cells_from(rows));

    let (top_reason, impact) = match (analysis.kind, analysis.usual_fail) {
        (ExplanationKind::Concentrated | ExplanationKind::Everywhere, usual_fail) => {
            let reasons = fetch_all::<ReasonRow>(
                reasons_query(query, sr_dimension, window, &analysis.slice).build(&client),
            )
            .await?;
            let impact = match usual_fail {
                Some(_) => {
                    super::incident_impact::load_slice(
                        &client,
                        query,
                        sr_dimension,
                        window,
                        &analysis.slice,
                    )
                    .await?
                }
                None => Vec::new(),
            };
            (rising_reason(&reasons), impact)
        }
        _ => (None, Vec::new()),
    };

    let (baseline_start_ms, baseline_end_ms) = baseline_window(window.0, window.1);
    Ok(analysis.into_response(
        query.merchant_id.clone(),
        window,
        (baseline_start_ms, baseline_end_ms),
        top_reason,
        impact,
    ))
}

/// Settled outcomes of a group of payments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Outcomes {
    pub success: u64,
    pub failure: u64,
}

impl Outcomes {
    fn total(self) -> u64 {
        self.success + self.failure
    }

    fn add(&mut self, other: Self) {
        self.success += other.success;
        self.failure += other.failure;
    }
}

/// One attribute combination: its values (indexed like [`ATTRIBUTES`]) and outcomes per period.
#[derive(Debug, Clone)]
pub struct Cell {
    pub values: [String; ATTRIBUTE_COUNT],
    pub incident: Outcomes,
    pub baseline: Outcomes,
}

fn cells_from(rows: Vec<CubeRow>) -> Vec<Cell> {
    let mut cells: BTreeMap<[String; ATTRIBUTE_COUNT], Cell> = BTreeMap::new();
    for row in rows {
        let values = [
            row.connector,
            row.a_payment_method,
            row.a_payment_method_type,
            row.a_card_network,
            row.a_card_is_in,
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
    cells.into_values().collect()
}

/// An attribute (index into [`ATTRIBUTES`]) fixed to one value.
type Condition = (usize, String);

fn matches(cell: &Cell, slice: &[Condition]) -> bool {
    slice
        .iter()
        .all(|(index, value)| cell.values[*index] == *value)
}

fn totals(cells: &[Cell], slice: &[Condition]) -> (Outcomes, Outcomes) {
    let mut incident = Outcomes::default();
    let mut baseline = Outcomes::default();
    for cell in cells.iter().filter(|cell| matches(cell, slice)) {
        incident.add(cell.incident);
        baseline.add(cell.baseline);
    }
    (incident, baseline)
}

/// A slice's usual failure rate: its own baseline, shrunk toward `prior` (its parent's rate).
fn usual_fail_rate(baseline: Outcomes, prior: f64) -> f64 {
    (baseline.failure as f64 + PRIOR_OUTCOMES * prior) / (baseline.total() as f64 + PRIOR_OUTCOMES)
}

#[derive(Debug, Clone, Copy)]
struct Assessment {
    incident: Outcomes,
    usual_fail: f64,
    excess: f64,
    significant: bool,
}

fn judged(incident: Outcomes, usual_fail: f64) -> Assessment {
    let total = incident.total();
    let excess = incident.failure as f64 - total as f64 * usual_fail;
    Assessment {
        incident,
        usual_fail,
        excess,
        significant: total > 0
            && excess > 0.0
            && failure_tail(incident.failure, total, usual_fail) < MAX_CHANCE,
    }
}

fn assess(cells: &[Cell], slice: &[Condition], prior: f64) -> Assessment {
    let (incident, baseline) = totals(cells, slice);
    judged(incident, usual_fail_rate(baseline, prior))
}

/// The values `index` takes among the slice's payments in the window.
fn values_of(cells: &[Cell], slice: &[Condition], index: usize) -> BTreeSet<String> {
    cells
        .iter()
        .filter(|cell| cell.incident.total() > 0 && matches(cell, slice))
        .map(|cell| cell.values[index].clone())
        .collect()
}

fn with(slice: &[Condition], condition: Condition) -> Vec<Condition> {
    let mut narrower = slice.to_vec();
    narrower.push(condition);
    narrower
}

/// How the values of one attribute fared: degraded beyond chance, or not, with their numbers.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Verdicts {
    pub degraded: Vec<String>,
    pub healthy: Vec<String>,
    /// `(value, assessment)` for every judged value, worst approval first.
    values: Vec<(String, Outcomes, f64, bool)>,
}

fn verdicts(
    cells: &[Cell],
    slices: impl Iterator<Item = (String, Vec<Condition>)>,
    prior: f64,
) -> Verdicts {
    let mut verdicts = Verdicts::default();
    for (value, slice) in slices {
        let assessment = assess(cells, &slice, prior);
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
    let approval = |outcomes: &Outcomes| outcomes.success as f64 / outcomes.total().max(1) as f64;
    verdicts
        .values
        .sort_by(|a, b| approval(&a.1).total_cmp(&approval(&b.1)));
    verdicts
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mix {
    pub attribute: usize,
    pub value: String,
    pub share_before: f64,
    pub share_now: f64,
    pub usual_fail: f64,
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
    pub mix: Option<Mix>,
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
            mix: None,
        }
    }

    fn into_response(
        self,
        merchant_id: String,
        (start_ms, end_ms): (i64, i64),
        (baseline_start_ms, baseline_end_ms): (i64, i64),
        top_reason: Option<String>,
        impact: Vec<ExplanationImpact>,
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
            top_reason,
            mix: self.mix.map(|mix| ExplanationMix {
                attribute: ATTRIBUTES[mix.attribute],
                value: mix.value,
                share_before: mix.share_before * 100.0,
                share_now: mix.share_now * 100.0,
                usual_approval: (1.0 - mix.usual_fail) * 100.0,
            }),
            impact,
        }
    }
}

/// Find the smallest slice that holds the window's excess failures.
pub fn analyse(cells: &[Cell]) -> Analysis {
    let (incident, baseline) = totals(cells, &[]);
    if incident.total() == 0 || baseline.total() < MIN_BASELINE_OUTCOMES {
        return Analysis::plain(ExplanationKind::InsufficientData, incident, None);
    }
    let usual = baseline.failure as f64 / baseline.total() as f64;
    let root = judged(incident, usual);
    if !root.significant {
        return Analysis::plain(ExplanationKind::NoDrop, incident, Some(usual));
    }

    // Failures each combination's usual rate predicts; if they explain the drop, the mix moved.
    let expected: f64 = cells
        .iter()
        .map(|cell| cell.incident.total() as f64 * usual_fail_rate(cell.baseline, usual))
        .sum();
    let mix_rate = (expected / incident.total() as f64).clamp(0.0, 1.0);
    if !judged(incident, mix_rate).significant {
        let mut analysis = Analysis::plain(ExplanationKind::MixShift, incident, Some(usual));
        analysis.mix = largest_mix_shift(cells, incident, baseline, usual);
        return analysis;
    }

    let mut slice: Vec<Condition> = Vec::new();
    let mut node = root;
    loop {
        let mut best: Option<(Condition, Assessment)> = None;
        for index in 0..ATTRIBUTE_COUNT {
            if slice.iter().any(|(used, _)| *used == index) {
                continue;
            }
            let values = values_of(cells, &slice, index);
            if values.len() < 2 {
                continue;
            }
            for value in values {
                let narrower = with(&slice, (index, value.clone()));
                let candidate = assess(cells, &narrower, node.usual_fail);
                if !candidate.significant {
                    continue;
                }
                // The attribute's other values under the same conditions.
                let (slice_incident, slice_baseline) = totals(cells, &slice);
                let (value_incident, value_baseline) = totals(cells, &narrower);
                let rest = judged(
                    Outcomes {
                        success: slice_incident.success - value_incident.success,
                        failure: slice_incident.failure - value_incident.failure,
                    },
                    usual_fail_rate(
                        Outcomes {
                            success: slice_baseline.success - value_baseline.success,
                            failure: slice_baseline.failure - value_baseline.failure,
                        },
                        node.usual_fail,
                    ),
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

    // A condition the rest of the slice already implies narrows nothing; report it as confounded.
    while let Some(position) = slice.iter().enumerate().position(|(position, (index, _))| {
        let rest: Vec<Condition> = slice
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != position)
            .map(|(_, condition)| condition.clone())
            .collect();
        !rest.is_empty() && values_of(cells, &rest, *index).len() == 1
    }) {
        slice.remove(position);
        let prior = if slice.is_empty() {
            usual
        } else {
            node.usual_fail
        };
        node = assess(cells, &slice, prior);
    }

    let kind = if slice.is_empty() {
        ExplanationKind::Everywhere
    } else {
        ExplanationKind::Concentrated
    };
    let in_slice = |index: usize| slice.iter().any(|(used, _)| *used == index);

    let spread = (0..ATTRIBUTE_COUNT)
        .filter(|index| !in_slice(*index))
        .filter_map(|index| {
            let values = values_of(cells, &slice, index);
            let verdicts = verdicts(
                cells,
                values
                    .into_iter()
                    .map(|value| (value.clone(), with(&slice, (index, value)))),
                node.usual_fail,
            );
            let judged = verdicts.degraded.len() + verdicts.healthy.len();
            (!verdicts.degraded.is_empty() && judged >= 2).then_some((index, verdicts))
        })
        .collect();

    let siblings = slice
        .iter()
        .enumerate()
        .filter_map(|(position, (index, own))| {
            let rest: Vec<Condition> = slice
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != position)
                .map(|(_, condition)| condition.clone())
                .collect();
            let prior = assess(cells, &rest, usual).usual_fail;
            let others = values_of(cells, &rest, *index)
                .into_iter()
                .filter(|value| value != own)
                .map(|value| (value.clone(), with(&rest, (*index, value))));
            let verdicts = verdicts(cells, others, prior);
            (!verdicts.degraded.is_empty() || !verdicts.healthy.is_empty())
                .then_some((*index, verdicts))
        })
        .collect();

    let confounded = if slice.is_empty() {
        Vec::new()
    } else {
        (0..ATTRIBUTE_COUNT)
            .filter(|index| !in_slice(*index) && ATTRIBUTES[*index].is_routed())
            .filter_map(|index| {
                let inside = values_of(cells, &slice, index);
                let everywhere = values_of(cells, &[], index);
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
        share_of_drop: Some((node.excess / root.excess).clamp(0.0, 1.0)),
        slice,
        spread,
        siblings,
        confounded,
        mix: None,
    }
}

/// The value whose traffic-share growth adds the most failures at its usual rate.
fn largest_mix_shift(
    cells: &[Cell],
    incident: Outcomes,
    baseline: Outcomes,
    usual: f64,
) -> Option<Mix> {
    let mut best: Option<(f64, Mix)> = None;
    for index in 0..ATTRIBUTE_COUNT {
        let mut values: BTreeSet<String> = values_of(cells, &[], index);
        values.extend(cells.iter().map(|cell| cell.values[index].clone()));
        for value in values {
            let (now, before) = totals(cells, &[(index, value.clone())]);
            let share_now = now.total() as f64 / incident.total() as f64;
            let share_before = before.total() as f64 / baseline.total() as f64;
            let usual_fail = usual_fail_rate(before, usual);
            let added = (share_now - share_before) * (usual_fail - usual);
            if added > 0.0 && best.as_ref().is_none_or(|(top, _)| added > *top) {
                best = Some((
                    added,
                    Mix {
                        attribute: index,
                        value,
                        share_before,
                        share_now,
                        usual_fail,
                    },
                ));
            }
        }
    }
    best.map(|(_, mix)| mix)
}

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

/// P(at least `failures` failures in `total` payments) when each fails with `rate`.
pub(crate) fn failure_tail(failures: u64, total: u64, rate: f64) -> f64 {
    if failures == 0 {
        return 1.0;
    }
    let rate = rate.clamp(1e-6, 1.0 - 1e-6);
    if total > 300 {
        // Normal approximation with continuity correction.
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

#[cfg(test)]
mod tests {
    use super::*;

    const NETWORKS: [&str; 3] = ["VISA", "MASTERCARD", "AMEX"];
    const CONNECTORS: [&str; 2] = ["stripe", "adyen"];
    const COUNTRIES: [&str; 2] = ["US", "GB"];
    const TYPES: [&str; 2] = ["CREDIT", "DEBIT"];

    /// Every connector × network × country × card type, approving `approval(...)` vs `usual`.
    fn grid(
        payments: u64,
        usual: f64,
        approval: impl Fn(&str, &str, &str, &str) -> f64,
    ) -> Vec<Cell> {
        let mut cells = Vec::new();
        for connector in CONNECTORS {
            for network in NETWORKS {
                for country in COUNTRIES {
                    for card_type in TYPES {
                        let rate = approval(connector, network, country, card_type);
                        let incident_success = (payments as f64 * rate).round() as u64;
                        let baseline_success = (payments as f64 * usual).round() as u64;
                        cells.push(Cell {
                            values: [
                                connector.to_string(),
                                "CARD".to_string(),
                                card_type.to_string(),
                                network.to_string(),
                                String::new(),
                                "USD".to_string(),
                                country.to_string(),
                                String::new(),
                            ],
                            incident: Outcomes {
                                success: incident_success,
                                failure: payments - incident_success,
                            },
                            baseline: Outcomes {
                                success: baseline_success,
                                failure: payments - baseline_success,
                            },
                        });
                    }
                }
            }
        }
        cells
    }

    fn slice_of(analysis: &Analysis) -> Vec<(TimelineDimension, &str)> {
        analysis
            .slice
            .iter()
            .map(|(index, value)| (ATTRIBUTES[*index], value.as_str()))
            .collect()
    }

    fn spread_of(analysis: &Analysis, attribute: TimelineDimension) -> Option<&Verdicts> {
        analysis
            .spread
            .iter()
            .find(|(index, _)| ATTRIBUTES[*index] == attribute)
            .map(|(_, verdicts)| verdicts)
    }

    #[test]
    fn a_network_failing_everywhere_is_the_network() {
        let analysis = analyse(&grid(
            60,
            0.93,
            |_, network, _, _| {
                if network == "VISA" {
                    0.30
                } else {
                    0.93
                }
            },
        ));
        assert_eq!(analysis.kind, ExplanationKind::Concentrated);
        assert_eq!(
            slice_of(&analysis),
            vec![(TimelineDimension::CardNetwork, "VISA")]
        );
        // Degraded on both connectors, so the connector is not the cause.
        let connectors = spread_of(&analysis, TimelineDimension::Connector).unwrap();
        assert_eq!(connectors.degraded.len(), 2);
        assert!(connectors.healthy.is_empty());
        // The other networks held up under the same conditions.
        let (_, siblings) = &analysis.siblings[0];
        assert_eq!(
            siblings.healthy,
            vec!["AMEX".to_string(), "MASTERCARD".to_string()]
        );
        assert!(analysis.confounded.is_empty());
        assert!(analysis.share_of_drop.unwrap() > 0.9);
    }

    #[test]
    fn traffic_skewed_to_one_connector_does_not_make_it_the_cause() {
        // Visa fails on both connectors; stripe carries 90% of it, yet it is not a stripe issue.
        let cells: Vec<Cell> = grid(
            60,
            0.93,
            |_, network, _, _| {
                if network == "VISA" {
                    0.30
                } else {
                    0.93
                }
            },
        )
        .into_iter()
        .map(|mut cell| {
            if cell.values[0] == "adyen" {
                let scale = |outcomes: Outcomes| Outcomes {
                    success: outcomes.success / 9,
                    failure: outcomes.failure / 9,
                };
                cell.incident = scale(cell.incident);
                cell.baseline = scale(cell.baseline);
            }
            cell
        })
        .collect();
        let analysis = analyse(&cells);
        assert_eq!(
            slice_of(&analysis),
            vec![(TimelineDimension::CardNetwork, "VISA")]
        );
        let connectors = spread_of(&analysis, TimelineDimension::Connector).unwrap();
        assert_eq!(connectors.degraded.len(), 2);
    }

    #[test]
    fn a_property_implied_by_the_slice_is_not_a_confound() {
        // Every Visa payment is a card payment; wallets exist too. That is not "can't separate".
        let mut cells = grid(
            60,
            0.93,
            |_, network, _, _| {
                if network == "VISA" {
                    0.30
                } else {
                    0.93
                }
            },
        );
        cells.push(Cell {
            values: [
                "stripe".to_string(),
                "WALLET".to_string(),
                "GOOGLE_PAY".to_string(),
                String::new(),
                String::new(),
                "USD".to_string(),
                "US".to_string(),
                String::new(),
            ],
            incident: Outcomes {
                success: 56,
                failure: 4,
            },
            baseline: Outcomes {
                success: 56,
                failure: 4,
            },
        });
        let analysis = analyse(&cells);
        assert_eq!(
            slice_of(&analysis),
            vec![(TimelineDimension::CardNetwork, "VISA")]
        );
        assert!(analysis.confounded.is_empty());
    }

    #[test]
    fn a_network_failing_on_one_connector_is_the_combination() {
        let analysis = analyse(&grid(60, 0.93, |connector, network, _, _| {
            if network == "VISA" && connector == "adyen" {
                0.30
            } else {
                0.93
            }
        }));
        let mut slice = slice_of(&analysis);
        slice.sort_by_key(|(attribute, _)| attribute.column());
        assert_eq!(
            slice,
            vec![
                (TimelineDimension::CardNetwork, "VISA"),
                (TimelineDimension::Connector, "adyen"),
            ]
        );
        // Visa on the other connector, and other networks on this one, were fine.
        let healthy: Vec<_> = analysis
            .siblings
            .iter()
            .flat_map(|(_, verdicts)| verdicts.healthy.clone())
            .collect();
        assert!(healthy.contains(&"stripe".to_string()));
        assert!(healthy.contains(&"MASTERCARD".to_string()));
    }

    #[test]
    fn a_connector_failing_for_everything_is_the_connector() {
        let analysis = analyse(&grid(60, 0.93, |connector, _, _, _| {
            if connector == "adyen" {
                0.10
            } else {
                0.93
            }
        }));
        assert_eq!(
            slice_of(&analysis),
            vec![(TimelineDimension::Connector, "adyen")]
        );
        let networks = spread_of(&analysis, TimelineDimension::CardNetwork).unwrap();
        assert_eq!(networks.degraded.len(), 3);
    }

    #[test]
    fn a_drop_on_every_slice_is_everywhere() {
        let analysis = analyse(&grid(60, 0.93, |_, _, _, _| 0.40));
        assert_eq!(analysis.kind, ExplanationKind::Everywhere);
        assert!(analysis.slice.is_empty());
        assert_eq!(
            spread_of(&analysis, TimelineDimension::Connector)
                .unwrap()
                .degraded
                .len(),
            2
        );
    }

    #[test]
    fn noise_is_no_drop() {
        let analysis = analyse(&grid(60, 0.93, |connector, _, country, _| {
            if connector == "adyen" && country == "GB" {
                0.90
            } else {
                0.93
            }
        }));
        assert_eq!(analysis.kind, ExplanationKind::NoDrop);
    }

    #[test]
    fn a_slice_whose_traffic_all_went_one_way_is_confounded() {
        // Visa only ever went to adyen, so Visa and adyen can't be told apart.
        let cells: Vec<Cell> = grid(
            60,
            0.93,
            |_, network, _, _| {
                if network == "VISA" {
                    0.30
                } else {
                    0.93
                }
            },
        )
        .into_iter()
        .filter(|cell| !(cell.values[3] == "VISA" && cell.values[0] == "stripe"))
        .collect();
        let analysis = analyse(&cells);
        assert_eq!(analysis.kind, ExplanationKind::Concentrated);
        let separable: Vec<_> = analysis
            .confounded
            .iter()
            .map(|(index, value)| (ATTRIBUTES[*index], value.as_str()))
            .collect();
        assert_eq!(
            slice_of(&analysis),
            vec![(TimelineDimension::CardNetwork, "VISA")]
        );
        assert_eq!(separable, vec![(TimelineDimension::Connector, "adyen")]);
    }

    #[test]
    fn more_traffic_to_a_weaker_slice_is_a_mix_shift() {
        // Amex always approves 70%, the rest 95%; in the window Amex's traffic grows tenfold.
        let mut cells = Vec::new();
        for (network, usual, before, now) in [
            ("VISA", 0.95, 500u64, 500u64),
            ("MASTERCARD", 0.95, 500, 500),
            ("AMEX", 0.70, 50, 500),
        ] {
            let ok = |n: u64| (n as f64 * usual).round() as u64;
            cells.push(Cell {
                values: [
                    "stripe".to_string(),
                    "CARD".to_string(),
                    "CREDIT".to_string(),
                    network.to_string(),
                    String::new(),
                    "USD".to_string(),
                    "US".to_string(),
                    String::new(),
                ],
                incident: Outcomes {
                    success: ok(now),
                    failure: now - ok(now),
                },
                baseline: Outcomes {
                    success: ok(before),
                    failure: before - ok(before),
                },
            });
        }
        let analysis = analyse(&cells);
        assert_eq!(analysis.kind, ExplanationKind::MixShift);
        let mix = analysis.mix.unwrap();
        assert_eq!(ATTRIBUTES[mix.attribute], TimelineDimension::CardNetwork);
        assert_eq!(mix.value, "AMEX");
        assert!(mix.share_now > mix.share_before);
    }

    #[test]
    fn too_little_history_is_insufficient() {
        let analysis = analyse(&grid(1, 0.93, |_, _, _, _| 0.0));
        assert_eq!(analysis.kind, ExplanationKind::InsufficientData);
    }

    #[test]
    fn the_rising_reason_beats_the_usual_one() {
        let row = |incident, reason: &str, count| ReasonRow {
            incident,
            reason: reason.to_string(),
            count,
        };
        // Insufficient funds is always most common; Do not honor is what grew.
        let rows = vec![
            row(0, "Insufficient funds", 80),
            row(0, "Do not honor", 5),
            row(1, "Insufficient funds", 90),
            row(1, "Do not honor", 70),
        ];
        assert_eq!(rising_reason(&rows).as_deref(), Some("Do not honor"));
    }

    #[test]
    fn the_failure_tail_matches_known_values() {
        // P(X >= 4 | n = 10, p = 0.1) = 0.0128
        assert!((failure_tail(4, 10, 0.1) - 0.0128).abs() < 1e-3);
        // Rare events on a large sample stay finite instead of underflowing.
        assert!(failure_tail(200, 300, 0.01) < 1e-12);
        assert_eq!(failure_tail(0, 50, 0.2), 1.0);
        // Normal approximation regime: about the mean is about a half.
        assert!((failure_tail(50, 1000, 0.05) - 0.5).abs() < 0.05);
    }

    #[test]
    fn the_baseline_is_the_stretch_before_the_incident() {
        let hour = 60 * 60 * 1000;
        assert_eq!(
            baseline_window(10 * hour, 10 * hour + 600_000),
            (9 * hour, 10 * hour)
        );
        assert_eq!(
            baseline_window(30 * hour, 32 * hour),
            (22 * hour, 30 * hour)
        );
        assert_eq!(
            baseline_window(100 * hour, 110 * hour),
            (76 * hour, 100 * hour)
        );
    }

    #[test]
    fn the_cube_reads_every_attribute_and_no_details() {
        let query = AnalyticsQuery {
            merchant_id: "m_1".to_string(),
            range: crate::analytics::models::AnalyticsRange::H1,
            start_ms: Some(0),
            end_ms: Some(1),
            page: 1,
            page_size: 20,
            payment_method_type: None,
            payment_method: None,
            card_network: None,
            card_is_in: None,
            currency: Some("USD".to_string()),
            country: None,
            auth_type: None,
            gateways: Vec::new(),
            routing_kind: crate::analytics::models::AnalyticsRoutingKind::MultiObjective,
        };
        let sql = cube_query(&query, None, (7_200_000, 7_800_000)).sql();
        for attribute in ATTRIBUTES {
            assert!(sql.contains(alias(attribute)), "{}", alias(attribute));
        }
        assert!(sql.contains("toUInt8(decided_at_ms >= 7200000) AS incident"));
        assert!(sql.contains("currency = ?"));
        assert!(!sql.contains("details"));
        // Only the impact queries (incident_impact) read the amount and retry columns.
        assert!(!sql.contains("amount"));
        assert!(!sql.contains("final_status"));
        let reasons = reasons_query(
            &query,
            None,
            (7_200_000, 7_800_000),
            &[(3, "VISA".to_string())],
        )
        .sql();
        assert!(reasons.contains("a_card_network = ?"));
    }
}
