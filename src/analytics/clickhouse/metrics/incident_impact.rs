//! What an incident cost per currency: failed amount beyond the usual rate, after smart retries.

use std::collections::BTreeMap;

use clickhouse::Row;
use serde::Deserialize;

use crate::analytics::models::{
    AnalyticsQuery, AnalyticsTimelineImpactResponse, ExplanationImpact, TimelineDimension,
    TimelineValueImpact,
};
use crate::error::ApiError;

use super::super::query::{BindArg, BoundQueryBuilder, FilterClause, SqlFragment};
use super::incident_explain::{alias, baseline_window, fragment_columns, Outcomes, ATTRIBUTES};
use super::transaction_timeline::{StoryQuery, StoryScope};

const IMPACT_ROW_LIMIT: u64 = 2_000;
const SLICE_KEY: &str = "slice";
const REST_KEY: &str = "rest";

/// Settled payments of one group and currency, in the baseline (`incident` 0) or the incident (1).
#[derive(Debug, Clone, Deserialize, Row)]
struct ImpactRow {
    pub incident: u8,
    pub key: String,
    pub currency: String,
    pub payments: u64,
    pub priced: u64,
    pub failed: u64,
    pub recovered: u64,
    // ifNull keeps the sums non-nullable: a sum over no priced payment is 0, not NULL.
    pub attempted_amount: f64,
    pub failed_amount: f64,
    pub recovered_amount: f64,
}

/// What the impact query groups payments by.
enum ImpactGroup<'a> {
    /// The explained slice ([`SLICE_KEY`]) against the rest ([`REST_KEY`]), which gives the prior.
    Slice(&'a [(usize, String)]),
    /// Each value of a transaction-story split.
    Values(TimelineDimension),
}

impl StoryQuery for ImpactGroup<'_> {
    type Row = ImpactRow;

    fn build(&self, scope: &StoryScope<'_>) -> BoundQueryBuilder {
        let currency = alias(TimelineDimension::Currency);
        let (columns, key) = match self {
            ImpactGroup::Slice(_) => (
                fragment_columns(),
                format!("if(in_slice, '{SLICE_KEY}', '{REST_KEY}')"),
            ),
            ImpactGroup::Values(TimelineDimension::Connector) => (
                vec![(TimelineDimension::Currency.column(), currency)],
                "connector".to_string(),
            ),
            ImpactGroup::Values(dimension) => (
                vec![
                    (dimension.column(), "split_value"),
                    (TimelineDimension::Currency.column(), currency),
                ],
                "split_value".to_string(),
            ),
        };
        let fragment = scope.with_baseline().payments(&columns, true);
        let fragment = match self {
            ImpactGroup::Slice(slice) => Self::flag_slice(fragment, slice),
            ImpactGroup::Values(_) => fragment,
        };
        // Settled is the routed outcome; a failure a smart retry recovered is no longer failed.
        let mut builder = BoundQueryBuilder::from_fragment(fragment);
        builder.extend_selects([
            scope.incident_flag(),
            format!("{key} AS key"),
            format!("{currency} AS currency"),
            "toUInt64(greatest(sum(n_success + n_failure), 0)) AS payments".to_string(),
            "toUInt64(greatest(sumIf(n_success + n_failure, isNotNull(amount)), 0)) AS priced"
                .to_string(),
            "toUInt64(greatest(sum(n_failure) - sum(n_recovered), 0)) AS failed".to_string(),
            "sum(n_recovered) AS recovered".to_string(),
            "toFloat64(ifNull(sum(amount * (n_success + n_failure)), 0)) AS attempted_amount"
                .to_string(),
            "toFloat64(greatest(ifNull(sum(amount * n_failure), 0) - ifNull(sum(amount * n_recovered), 0), 0)) \
             AS failed_amount"
                .to_string(),
            "toFloat64(ifNull(sum(amount * n_recovered), 0)) AS recovered_amount".to_string(),
        ]);
        builder.add_filter(FilterClause::raw(
            "n_success != 0 OR n_failure != 0 OR n_recovered != 0",
        ));
        builder.extend_group_bys(["incident", "key", "currency"]);
        builder.set_limit(Some(IMPACT_ROW_LIMIT));
        builder
    }
}

impl ImpactGroup<'_> {
    /// `fragment` with an `in_slice` column: 1 on payments matching every condition of `slice`.
    fn flag_slice(fragment: SqlFragment, slice: &[(usize, String)]) -> SqlFragment {
        let predicate = if slice.is_empty() {
            "1".to_string()
        } else {
            slice
                .iter()
                .map(|(index, _)| format!("{} = ?", alias(ATTRIBUTES[*index])))
                .collect::<Vec<_>>()
                .join(" AND ")
        };
        // Binds follow the text: the slice values come before the fragment's own.
        let mut binds: Vec<BindArg> = slice
            .iter()
            .map(|(_, value)| BindArg::from(value.clone()))
            .collect();
        binds.extend(fragment.binds().iter().cloned());
        SqlFragment::with_binds(
            format!(
                "(SELECT *, toUInt8({predicate}) AS in_slice FROM {})",
                fragment.sql()
            ),
            binds,
        )
    }
}

/// Failure rate of `rows` (baseline rows of one group), blended with `prior`.
fn usual_fail(rows: &[&ImpactRow], prior: f64) -> f64 {
    let payments: u64 = rows.iter().map(|row| row.payments).sum();
    let failure: u64 = rows.iter().map(|row| row.failed).sum();
    let success = payments - failure;
    Outcomes { success, failure }.usual_fail_rate(prior)
}

/// Each group's cost per currency, largest first, against its baseline blended with the
/// failure rate of all baseline rows.
fn impacts(rows: &[ImpactRow]) -> BTreeMap<String, Vec<ExplanationImpact>> {
    let baseline: Vec<&ImpactRow> = rows.iter().filter(|row| row.incident == 0).collect();
    let prior = {
        let payments: u64 = baseline.iter().map(|row| row.payments).sum();
        let failed: u64 = baseline.iter().map(|row| row.failed).sum();
        failed as f64 / payments.max(1) as f64
    };
    let mut by_key: BTreeMap<String, Vec<ExplanationImpact>> = BTreeMap::new();
    for row in rows
        .iter()
        .filter(|row| row.incident == 1 && row.payments > 0)
    {
        let own: Vec<&ImpactRow> = baseline
            .iter()
            .copied()
            .filter(|b| b.key == row.key)
            .collect();
        let usual = usual_fail(&own, prior);
        by_key
            .entry(row.key.clone())
            .or_default()
            .push(ExplanationImpact {
                currency: row.currency.clone(),
                payments: row.payments,
                priced_payments: row.priced,
                failed_payments: row.failed,
                excess_failed_payments: (row.failed as f64 - usual * row.payments as f64).max(0.0),
                attempted_amount: row.attempted_amount,
                failed_amount: row.failed_amount,
                excess_failed_amount: (row.failed_amount - usual * row.attempted_amount).max(0.0),
                recovered_payments: row.recovered,
                recovered_amount: row.recovered_amount,
            });
    }
    for entries in by_key.values_mut() {
        entries.sort_by(|a, b| b.excess_failed_amount.total_cmp(&a.excess_failed_amount));
    }
    by_key
}

/// The explained slice's cost, judged against the rest of the page's payments as the prior.
pub(crate) async fn load_slice(
    client: &clickhouse::Client,
    scope: &StoryScope<'_>,
    slice: &[(usize, String)],
) -> Result<Vec<ExplanationImpact>, ApiError> {
    let rows = ImpactGroup::Slice(slice).fetch(client, scope).await?;
    Ok(impacts(&rows).remove(SLICE_KEY).unwrap_or_default())
}

/// The incident's cost on each value of `dimension`, within the page's filters.
pub async fn load_by_value(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    dimension: TimelineDimension,
    sr_dimension: Option<&str>,
    window: (i64, i64),
) -> Result<AnalyticsTimelineImpactResponse, ApiError> {
    let scope = StoryScope {
        query,
        sr_dimension,
        window,
    };
    let rows = ImpactGroup::Values(dimension).fetch(client, &scope).await?;
    let (baseline_start_ms, baseline_end_ms) = baseline_window(window.0, window.1);
    let mut values: Vec<TimelineValueImpact> = impacts(&rows)
        .into_iter()
        .flat_map(|(value, entries)| {
            entries.into_iter().map(move |impact| TimelineValueImpact {
                value: value.clone(),
                impact,
            })
        })
        .collect();
    values.sort_by(|a, b| {
        b.impact
            .excess_failed_amount
            .total_cmp(&a.impact.excess_failed_amount)
    });
    Ok(AnalyticsTimelineImpactResponse {
        merchant_id: query.merchant_id.clone(),
        dimension,
        start_ms: window.0,
        end_ms: window.1,
        baseline_start_ms,
        baseline_end_ms,
        values,
    })
}
