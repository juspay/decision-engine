//! What an incident cost per currency: failed amount beyond the usual rate, after smart retries.

use std::collections::BTreeMap;

use clickhouse::Row;
use serde::Deserialize;

use crate::analytics::models::{
    AnalyticsQuery, AnalyticsTimelineImpactResponse, ExplanationImpact, TimelineDimension,
    TimelineValueImpact,
};
use crate::error::ApiError;

use super::super::common::fetch_all;
use super::super::query::{BindArg, BoundQueryBuilder, FilterClause, SqlFragment};
use super::incident_explain::{alias, baseline_window, fragment_columns, ATTRIBUTES};
use super::transaction_timeline::{final_outcome_expr, outcome_expr, payments_fragment};

/// Pseudo-outcomes at the prior rate blended into a group's baseline, for thin history.
const PRIOR_OUTCOMES: f64 = 20.0;
const IMPACT_ROW_LIMIT: u64 = 2_000;
const SLICE_KEY: &str = "slice";
const REST_KEY: &str = "rest";

/// Settled payments of one group and currency, in the baseline (`incident` 0) or the incident (1).
#[derive(Debug, Clone, Deserialize, Row)]
pub(crate) struct ImpactRow {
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
pub(crate) enum ImpactGroup<'a> {
    /// The explained slice ([`SLICE_KEY`]) against the rest ([`REST_KEY`]), which gives the prior.
    Slice(&'a [(usize, String)]),
    /// Each value of a transaction-story split.
    Values(TimelineDimension),
}

pub(crate) fn impact_query(
    query: &AnalyticsQuery,
    sr_dimension: Option<&str>,
    (start_ms, end_ms): (i64, i64),
    group: &ImpactGroup<'_>,
) -> BoundQueryBuilder {
    let (baseline_start_ms, _) = baseline_window(start_ms, end_ms);
    let currency = alias(TimelineDimension::Currency);
    let (columns, key) = match group {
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
    let fragment = payments_fragment(
        query,
        sr_dimension,
        (baseline_start_ms, end_ms),
        &columns,
        true,
    );
    let fragment = match group {
        ImpactGroup::Slice(slice) => flag_slice(fragment, slice),
        ImpactGroup::Values(_) => fragment,
    };
    let routed = outcome_expr();
    let settled = final_outcome_expr();
    let recovered = format!("{routed} = 'failure' AND {settled} = 'success' AND retried = 1");
    let mut builder = BoundQueryBuilder::from_fragment(fragment);
    builder.extend_selects([
        format!("toUInt8(decided_at_ms >= {start_ms}) AS incident"),
        format!("{key} AS key"),
        format!("{currency} AS currency"),
        "count() AS payments".to_string(),
        "countIf(isNotNull(amount)) AS priced".to_string(),
        format!("countIf({settled} = 'failure') AS failed"),
        format!("countIf({recovered}) AS recovered"),
        "toFloat64(ifNull(sum(amount), 0)) AS attempted_amount".to_string(),
        format!("toFloat64(ifNull(sumIf(amount, {settled} = 'failure'), 0)) AS failed_amount"),
        format!("toFloat64(ifNull(sumIf(amount, {recovered}), 0)) AS recovered_amount"),
    ]);
    builder.add_filter(FilterClause::raw(format!("{settled} != 'pending'")));
    builder.extend_group_bys(["incident", "key", "currency"]);
    builder.set_limit(Some(IMPACT_ROW_LIMIT));
    builder
}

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

/// Failure rate of `rows` (baseline rows of one group), blended with `prior`.
fn usual_fail(rows: &[&ImpactRow], prior: f64) -> f64 {
    let payments: u64 = rows.iter().map(|row| row.payments).sum();
    let failed: u64 = rows.iter().map(|row| row.failed).sum();
    (failed as f64 + PRIOR_OUTCOMES * prior) / (payments as f64 + PRIOR_OUTCOMES)
}

/// Each group's cost per currency, largest first, against its baseline blended with `prior`.
pub(crate) fn impacts(
    rows: &[ImpactRow],
    prior: Option<f64>,
) -> BTreeMap<String, Vec<ExplanationImpact>> {
    let baseline: Vec<&ImpactRow> = rows.iter().filter(|row| row.incident == 0).collect();
    let prior = prior.unwrap_or_else(|| {
        let payments: u64 = baseline.iter().map(|row| row.payments).sum();
        let failed: u64 = baseline.iter().map(|row| row.failed).sum();
        failed as f64 / payments.max(1) as f64
    });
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
    query: &AnalyticsQuery,
    sr_dimension: Option<&str>,
    window: (i64, i64),
    slice: &[(usize, String)],
) -> Result<Vec<ExplanationImpact>, ApiError> {
    let rows = fetch_all::<ImpactRow>(
        impact_query(query, sr_dimension, window, &ImpactGroup::Slice(slice)).build(client),
    )
    .await?;
    Ok(impacts(&rows, None).remove(SLICE_KEY).unwrap_or_default())
}

/// The incident's cost on each value of `dimension`, within the page's filters.
pub async fn load_by_value(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    dimension: TimelineDimension,
    sr_dimension: Option<&str>,
    window: (i64, i64),
) -> Result<AnalyticsTimelineImpactResponse, ApiError> {
    let client = super::super::guard::spilling_join(client);
    let rows = fetch_all::<ImpactRow>(
        impact_query(query, sr_dimension, window, &ImpactGroup::Values(dimension)).build(&client),
    )
    .await?;
    let (baseline_start_ms, baseline_end_ms) = baseline_window(window.0, window.1);
    let mut values: Vec<TimelineValueImpact> = impacts(&rows, None)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn row(
        incident: u8,
        key: &str,
        currency: &str,
        payments: u64,
        failed: u64,
        recovered: u64,
        attempted_amount: f64,
        failed_amount: f64,
    ) -> ImpactRow {
        ImpactRow {
            incident,
            key: key.to_string(),
            currency: currency.to_string(),
            payments,
            priced: payments,
            failed,
            recovered,
            attempted_amount,
            failed_amount,
            recovered_amount: recovered as f64 * 100.0,
        }
    }

    fn query() -> AnalyticsQuery {
        AnalyticsQuery {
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
            currency: None,
            country: None,
            auth_type: None,
            gateways: Vec::new(),
            routing_kind: crate::analytics::models::AnalyticsRoutingKind::MultiObjective,
        }
    }

    #[test]
    fn each_value_is_judged_against_its_own_usual_failure_rate() {
        // adyen usually fails 10% and fails 60 of 100 in the incident; stripe stays at its 5%.
        let rows = vec![
            row(0, "adyen", "USD", 1_000, 100, 0, 100_000.0, 10_000.0),
            row(0, "stripe", "USD", 1_000, 50, 0, 100_000.0, 5_000.0),
            row(1, "adyen", "USD", 100, 60, 3, 10_000.0, 6_000.0),
            row(1, "stripe", "USD", 100, 5, 0, 10_000.0, 500.0),
        ];
        let by_value = impacts(&rows, None);
        let adyen = &by_value["adyen"][0];
        // The blend with 20 pseudo-outcomes at the overall 7.5% moves adyen's usual rate a hair.
        let usual = (100.0 + 20.0 * 0.075) / 1_020.0;
        assert!((adyen.excess_failed_payments - (60.0 - usual * 100.0)).abs() < 1e-9);
        assert!((adyen.excess_failed_amount - (6_000.0 - usual * 10_000.0)).abs() < 1e-9);
        assert_eq!(adyen.recovered_payments, 3);
        assert!((adyen.recovered_amount - 300.0).abs() < 1e-9);
        assert!(by_value["stripe"][0].excess_failed_amount < 5.0);
    }

    #[test]
    fn a_slice_with_no_history_is_judged_against_the_rest_after_retries() {
        // No slice history: it is judged on the rest's 5%, so 60 of 100 failed is 55 extra.
        let rows = vec![
            row(0, REST_KEY, "USD", 1_000, 50, 0, 100_000.0, 5_000.0),
            row(1, SLICE_KEY, "USD", 100, 60, 0, 10_000.0, 6_000.0),
        ];
        let slice = &impacts(&rows, None)[SLICE_KEY][0];
        assert!((slice.excess_failed_payments - 55.0).abs() < 1e-9);
        assert!((slice.excess_failed_amount - 5_500.0).abs() < 1e-9);
    }

    #[test]
    fn currencies_stay_separate_and_the_largest_excess_comes_first() {
        let rows = vec![
            row(0, "", "USD", 1_000, 100, 0, 0.0, 0.0),
            row(1, "", "EUR", 50, 5, 0, 2_000.0, 200.0),
            row(1, "", "USD", 100, 60, 0, 10_000.0, 6_000.0),
            row(1, "", "GBP", 0, 0, 0, 0.0, 0.0),
        ];
        let slice = impacts(&rows, Some(0.1));
        let entries = &slice[""];
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].currency, "USD");
        assert_eq!(entries[1].currency, "EUR");
        assert!(entries[1].excess_failed_amount < 1.0);
    }

    #[test]
    fn the_queries_read_the_final_outcome_and_never_details() {
        let window = (7_200_000, 7_800_000);
        let by_connector = impact_query(
            &query(),
            None,
            window,
            &ImpactGroup::Values(TimelineDimension::Connector),
        )
        .sql();
        assert!(by_connector.contains("connector AS key"));
        assert!(by_connector.contains("argMax(amount, created_at_ms) AS amount"));
        assert!(by_connector.contains("max(is_smart_retry) AS retried"));
        assert!(by_connector.contains("toUInt8(decided_at_ms >= 7200000) AS incident"));
        assert!(by_connector.contains("GROUP BY incident, key, currency"));
        assert!(!by_connector.contains("details"));

        let by_cluster = impact_query(
            &query(),
            None,
            window,
            &ImpactGroup::Values(TimelineDimension::SrDimension),
        )
        .sql();
        assert!(
            by_cluster.contains("argMax(ifNull(sr_dimension, ''), created_at_ms) AS split_value")
        );

        let slice = [(3, "VISA".to_string())];
        let sliced = impact_query(&query(), None, window, &ImpactGroup::Slice(&slice)).sql();
        assert!(sliced.contains("toUInt8(a_card_network = ?) AS in_slice"));
        assert!(sliced.contains("if(in_slice, 'slice', 'rest') AS key"));
        // The rest of the merchant's payments stay in, as the prior.
        assert!(!sliced.contains("WHERE a_card_network"));
    }
}
