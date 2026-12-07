//! The merchant's payments over time, split by one payment attribute and the connector that
//! processed them, with what came of each: the input to the analytics "transaction story".
//!
//! A payment is counted once, in the bucket it was first decided in, under the connector its
//! latest reported outcome names (falling back to the decided connector while none is reported).

use std::collections::{BTreeMap, BTreeSet};

use clickhouse::Row;
use serde::Deserialize;

use crate::analytics::flow::FlowType;
use crate::analytics::models::{
    AnalyticsQuery, TimelineApiError, TimelineApproach, TimelineDimension, TimelineDimensionOption,
    TimelineFailureReason, TimelinePoint,
};
use crate::error::ApiError;
use crate::feedback::gateway_scoring_service::{txn_failure_states, txn_success_states};

use super::super::common::{
    fetch_all, static_flow_type_in_sql, ALL_DECISION_FLOW_TYPES, DOMAIN_TABLE,
    OVERVIEW_ERROR_FLOW_TYPES,
};
use super::super::filters::{analytics_dimension_filters, base_window_filters, merchant_filter};
use super::super::query::{BindArg, BoundQueryBuilder, FilterClause, OrderClause, SqlFragment};
use super::auth_rate::status_in_sql;

const OUTCOME_FLOW_TYPES: &[FlowType] = &[
    FlowType::UpdateGatewayScoreUpdate,
    FlowType::UpdateGatewayScoreSkipped,
];

/// Outcomes land after the decision; this much past the window still counts toward it.
const OUTCOME_SLACK_MS: i64 = 6 * 60 * 60 * 1000;

/// Bars per chart the bucket size aims for, and the sizes it picks from.
const TARGET_BUCKETS: i64 = 48;
const MINUTE_MS: i64 = 60 * 1000;
const BUCKET_STEPS_MS: &[i64] = &[
    MINUTE_MS,
    2 * MINUTE_MS,
    5 * MINUTE_MS,
    10 * MINUTE_MS,
    15 * MINUTE_MS,
    30 * MINUTE_MS,
    60 * MINUTE_MS,
    2 * 60 * MINUTE_MS,
    3 * 60 * MINUTE_MS,
    4 * 60 * MINUTE_MS,
    6 * 60 * MINUTE_MS,
    12 * 60 * MINUTE_MS,
    24 * 60 * MINUTE_MS,
];

/// Grouped rows are capped so a pathological dimension can't flood the response.
const ROW_LIMIT: u64 = 50_000;
const ERROR_ROW_LIMIT: u64 = 2_000;
/// SR dimensions listed per window, busiest first.
const DIMENSION_LIMIT: u64 = 200;
/// Distinct values sampled per attribute and dimension: enough to tell one value from several.
const VALUE_SAMPLE: u32 = 6;

/// The failure reason the merchant reported with the outcome: the PSP message, else its code.
/// Read from the `error_message` / `error_code` columns `/update-gateway-score` fills, not from
/// `details`: parsing that JSON was ~85% of the bytes this query read.
const FAILURE_REASON_EXPR: &str = "multiIf(\
ifNull(error_message, '') != '', assumeNotNull(error_message), \
ifNull(error_code, '') != '', concat('Error code ', assumeNotNull(error_code)), \
'')";

#[derive(Debug, Clone, Deserialize, Row)]
struct GroupRow {
    bucket_ms: i64,
    value: String,
    connector: String,
    outcome: String,
    reason: String,
    approach: String,
    count: u64,
}

#[derive(Debug, Clone, Deserialize, Row)]
struct ErrorRow {
    bucket_ms: i64,
    route: String,
    error_code: String,
    error_message: String,
    count: u64,
}

/// One SR dimension's payments, and a sample of the values each attribute takes in it.
#[derive(Debug, Clone, Deserialize, Row)]
struct DimensionRow {
    dimension: String,
    payments: u64,
    gateway: Vec<String>,
    payment_method: Vec<String>,
    payment_method_type: Vec<String>,
    card_network: Vec<String>,
    currency: Vec<String>,
    country: Vec<String>,
    auth_type: Vec<String>,
}

impl DimensionRow {
    /// The sampled values of a split's attribute; empty for the SR dimension itself.
    fn values(&self, split: TimelineDimension) -> &[String] {
        match split {
            TimelineDimension::Connector => &self.gateway,
            TimelineDimension::PaymentMethod => &self.payment_method,
            TimelineDimension::PaymentMethodType => &self.payment_method_type,
            TimelineDimension::CardNetwork => &self.card_network,
            TimelineDimension::Currency => &self.currency,
            TimelineDimension::Country => &self.country,
            TimelineDimension::AuthType => &self.auth_type,
            TimelineDimension::SrDimension => &[],
        }
    }
}

/// The SR dimensions in a window and the splits worth offering across all of them.
pub struct TimelineDimensions {
    pub dimensions: Vec<TimelineDimensionOption>,
    pub splits: Vec<TimelineDimension>,
}

pub struct TimelineSeries {
    pub points: Vec<TimelinePoint>,
    pub failure_reasons: Vec<TimelineFailureReason>,
    pub approaches: Vec<TimelineApproach>,
}

impl TimelineSeries {
    /// Drops every bucket from `cut_ms` on.
    pub fn truncate_at(&mut self, cut_ms: i64) {
        self.points.retain(|point| point.bucket_ms < cut_ms);
        self.failure_reasons
            .retain(|reason| reason.bucket_ms < cut_ms);
        self.approaches
            .retain(|approach| approach.bucket_ms < cut_ms);
    }
}

/// Rows of complete buckets only: past `limit` rows, the bucket the query stopped in and every
/// later one are dropped, and that bucket's start is returned. Rows must be ordered by bucket.
fn complete_buckets<T>(
    mut rows: Vec<T>,
    limit: u64,
    bucket_of: impl Fn(&T) -> i64,
) -> (Vec<T>, Option<i64>) {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let Some(cut_ms) = rows.get(limit).map(&bucket_of) else {
        return (rows, None);
    };
    rows.retain(|row| bucket_of(row) < cut_ms);
    (rows, Some(cut_ms))
}

/// The bucket size for a window: the smallest step that keeps the chart near `TARGET_BUCKETS`.
pub fn bucket_size_ms(start_ms: i64, end_ms: i64) -> i64 {
    let span = end_ms.saturating_sub(start_ms).max(1);
    BUCKET_STEPS_MS
        .iter()
        .copied()
        .find(|step| span / step <= TARGET_BUCKETS)
        .unwrap_or(24 * 60 * MINUTE_MS)
}

pub async fn load_series(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    dimension: TimelineDimension,
    sr_dimension: Option<&str>,
    window: (i64, i64),
    bucket_ms: i64,
) -> Result<(TimelineSeries, Option<i64>), ApiError> {
    let client = super::super::guard::spilling_join(client);
    let rows = fetch_all::<GroupRow>(
        series_query(query, dimension, sr_dimension, window, bucket_ms).build(&client),
    )
    .await?;
    let (rows, cut_ms) = complete_buckets(rows, ROW_LIMIT, |row| row.bucket_ms);
    Ok((aggregate(rows), cut_ms))
}

pub async fn load_dimensions(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    window: (i64, i64),
) -> Result<TimelineDimensions, ApiError> {
    let rows = fetch_all::<DimensionRow>(dimensions_query(query, window).build(client)).await?;
    Ok(fold_dimensions(rows))
}

pub async fn load_api_errors(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    window: (i64, i64),
    bucket_ms: i64,
) -> Result<(Vec<TimelineApiError>, Option<i64>), ApiError> {
    let rows = fetch_all::<ErrorRow>(errors_query(query, window, bucket_ms).build(client)).await?;
    let (rows, cut_ms) = complete_buckets(rows, ERROR_ROW_LIMIT, |row| row.bucket_ms);
    let errors = rows
        .into_iter()
        .map(|row| TimelineApiError {
            bucket_ms: row.bucket_ms,
            route: row.route,
            error_code: row.error_code,
            error_message: row.error_message,
            count: row.count as i64,
        })
        .collect();
    Ok((errors, cut_ms))
}

fn predicate_and_binds(filters: &[FilterClause]) -> (String, Vec<BindArg>) {
    let predicate = filters
        .iter()
        .map(FilterClause::predicate)
        .collect::<Vec<_>>()
        .join(" AND ");
    let binds = filters
        .iter()
        .flat_map(|filter| filter.binds().iter().cloned())
        .collect();
    (predicate, binds)
}

/// The merchant's decisions in the window, narrowed by the page's filters and SR dimension.
fn decision_filters(
    query: &AnalyticsQuery,
    sr_dimension: Option<&str>,
    (start_ms, end_ms): (i64, i64),
) -> Vec<FilterClause> {
    let mut filters = base_window_filters(start_ms, end_ms);
    filters.extend(merchant_filter(&query.merchant_id));
    filters.push(FilterClause::raw(format!(
        "flow_type IN {}",
        static_flow_type_in_sql(ALL_DECISION_FLOW_TYPES)
    )));
    filters.push(FilterClause::raw("payment_id IS NOT NULL"));
    filters.extend(analytics_dimension_filters(query));
    if let Some(sr_dimension) = sr_dimension {
        filters.push(FilterClause::eq("sr_dimension", sr_dimension.to_string()));
    }
    filters
}

/// One row per payment in the window with its routed (non-retry) outcome; `with_impact` adds money.
pub(crate) fn payments_fragment(
    query: &AnalyticsQuery,
    sr_dimension: Option<&str>,
    (start_ms, end_ms): (i64, i64),
    columns: &[(&str, &str)],
    with_impact: bool,
) -> SqlFragment {
    let decision_filters = decision_filters(query, sr_dimension, (start_ms, end_ms));
    let (decision_predicate, mut binds) = predicate_and_binds(&decision_filters);

    let mut outcome_filters =
        base_window_filters(start_ms, end_ms.saturating_add(OUTCOME_SLACK_MS));
    outcome_filters.extend(merchant_filter(&query.merchant_id));
    outcome_filters.push(FilterClause::raw(format!(
        "flow_type IN {}",
        static_flow_type_in_sql(OUTCOME_FLOW_TYPES)
    )));
    outcome_filters.push(FilterClause::raw("payment_id IS NOT NULL"));
    let (outcome_predicate, outcome_binds) = predicate_and_binds(&outcome_filters);
    binds.extend(outcome_binds);

    let decided_columns: String = columns
        .iter()
        .map(|(column, alias)| format!("argMax(ifNull({column}, ''), created_at_ms) AS {alias}, "))
        .collect();
    let mut joined_columns: String = columns
        .iter()
        .map(|(_, alias)| format!("d.{alias} AS {alias}, "))
        .collect();
    let mut decided_columns = decided_columns;
    let mut final_columns = String::new();
    if with_impact {
        decided_columns.push_str("argMax(amount, created_at_ms) AS amount, ");
        joined_columns
            .push_str("d.amount AS amount, o.final_status AS final_status, o.retried AS retried, ");
        final_columns.push_str(
            ", argMax(upper(ifNull(status, '')), created_at_ms) AS final_status, \
             max(is_smart_retry) AS retried",
        );
    }
    let decisions = format!(
        "SELECT assumeNotNull(payment_id) AS pid, \
         min(created_at_ms) AS decided_at_ms, \
         argMax(ifNull(gateway, ''), created_at_ms) AS decided_gateway, \
         {decided_columns}\
         argMax(ifNull(routing_approach, ''), created_at_ms) AS approach \
         FROM {DOMAIN_TABLE} WHERE {decision_predicate} GROUP BY pid"
    );
    let outcomes = format!(
        "SELECT assumeNotNull(payment_id) AS pid, \
         argMaxIf(upper(ifNull(status, '')), created_at_ms, is_smart_retry = 0) AS outcome_status, \
         argMaxIf(ifNull(gateway, ''), created_at_ms, is_smart_retry = 0) AS outcome_gateway, \
         argMaxIf({FAILURE_REASON_EXPR}, created_at_ms, is_smart_retry = 0) AS outcome_reason\
         {final_columns} \
         FROM {DOMAIN_TABLE} WHERE {outcome_predicate} GROUP BY pid"
    );
    let joined = format!(
        "(SELECT d.decided_at_ms AS decided_at_ms, {joined_columns}d.approach AS approach, \
         if(o.outcome_gateway != '', o.outcome_gateway, d.decided_gateway) AS connector, \
         o.outcome_status AS outcome_status, o.outcome_reason AS outcome_reason \
         FROM ({decisions}) AS d LEFT JOIN ({outcomes}) AS o ON d.pid = o.pid)"
    );
    SqlFragment::with_binds(joined, binds)
}

/// The SQL that classifies `outcome_status` from [`payments_fragment`].
pub(crate) fn outcome_expr() -> String {
    outcome_class("outcome_status")
}

/// [`outcome_expr`] for the payment's status after any smart retry (`final_status`, impact only).
pub(crate) fn final_outcome_expr() -> String {
    outcome_class("final_status")
}

fn outcome_class(column: &str) -> String {
    format!(
        "multiIf({column} IN {}, 'success', {column} IN {}, 'failure', 'pending')",
        status_in_sql(&txn_success_states()),
        status_in_sql(&txn_failure_states()),
    )
}

fn series_query(
    query: &AnalyticsQuery,
    dimension: TimelineDimension,
    sr_dimension: Option<&str>,
    window: (i64, i64),
    bucket_ms: i64,
) -> BoundQueryBuilder {
    let fragment = payments_fragment(
        query,
        sr_dimension,
        window,
        &[(dimension.column(), "dim_value")],
        false,
    );
    let failure_in = status_in_sql(&txn_failure_states());
    let value_expr = if dimension == TimelineDimension::Connector {
        "connector"
    } else {
        "dim_value"
    };

    let mut builder = BoundQueryBuilder::from_fragment(fragment);
    builder.extend_selects([
        format!("intDiv(decided_at_ms, {bucket_ms}) * {bucket_ms} AS bucket_ms"),
        format!("{value_expr} AS value"),
        "connector".to_string(),
        format!("{} AS outcome", outcome_expr()),
        format!("if(outcome_status IN {failure_in}, outcome_reason, '') AS reason"),
        "approach".to_string(),
        "count() AS count".to_string(),
    ]);
    builder.extend_group_bys([
        "bucket_ms",
        "value",
        "connector",
        "outcome",
        "reason",
        "approach",
    ]);
    builder.add_order_by(OrderClause::asc("bucket_ms"));
    // One row past the limit tells a cut-off result from a complete one.
    builder.set_limit(Some(ROW_LIMIT + 1));
    builder
}

/// Per SR dimension: its payments, and up to [`VALUE_SAMPLE`] distinct values of each attribute.
fn dimensions_query(query: &AnalyticsQuery, window: (i64, i64)) -> BoundQueryBuilder {
    let mut builder = BoundQueryBuilder::new(DOMAIN_TABLE);
    builder.extend_selects([
        "sr_dimension AS dimension".to_string(),
        "uniq(payment_id) AS payments".to_string(),
    ]);
    for split in TimelineDimension::ALL {
        if split == TimelineDimension::SrDimension {
            continue;
        }
        let column = split.column();
        builder.add_select(format!(
            "groupUniqArrayIf({VALUE_SAMPLE})(assumeNotNull({column}), ifNull({column}, '') != '') \
             AS {column}"
        ));
    }
    builder.extend_filters(decision_filters(query, None, window));
    builder.add_group_by("dimension");
    builder.add_order_by(OrderClause::desc("payments"));
    builder.set_limit(Some(DIMENSION_LIMIT));
    builder
}

/// The splits worth offering for a set of sampled values: connector always, and every other
/// attribute that takes more than one value (one value splits nothing; none means unused).
fn splits_for(values: impl Fn(TimelineDimension) -> usize) -> Vec<TimelineDimension> {
    TimelineDimension::ALL
        .into_iter()
        .filter(|split| match split {
            TimelineDimension::Connector => true,
            _ => values(*split) > 1,
        })
        .collect()
}

fn fold_dimensions(rows: Vec<DimensionRow>) -> TimelineDimensions {
    let mut union: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
    let mut dimensions = Vec::with_capacity(rows.len());
    for row in &rows {
        let mut fixed = BTreeMap::new();
        for split in TimelineDimension::ALL {
            let values = row.values(split);
            if split != TimelineDimension::Connector {
                if let [only] = values {
                    fixed.insert(split.column().to_string(), only.clone());
                }
            }
            union
                .entry(split.column())
                .or_default()
                .extend(values.iter().cloned());
        }
        dimensions.push(TimelineDimensionOption {
            value: row.dimension.clone(),
            payments: row.payments,
            fixed,
            splits: splits_for(|split| row.values(split).len()),
        });
    }
    let dimension_count = rows.len();
    let splits = splits_for(|split| match split {
        TimelineDimension::SrDimension => dimension_count,
        _ => union.get(split.column()).map_or(0, BTreeSet::len),
    });
    TimelineDimensions { dimensions, splits }
}

fn errors_query(
    query: &AnalyticsQuery,
    (start_ms, end_ms): (i64, i64),
    bucket_ms: i64,
) -> BoundQueryBuilder {
    let mut builder = BoundQueryBuilder::new(DOMAIN_TABLE);
    builder.extend_selects([
        format!("intDiv(created_at_ms, {bucket_ms}) * {bucket_ms} AS bucket_ms"),
        "ifNull(route, '') AS route".to_string(),
        "ifNull(error_code, '') AS error_code".to_string(),
        // One message per code, so free-text messages don't multiply the rows.
        "any(ifNull(error_message, '')) AS error_message".to_string(),
        "count() AS count".to_string(),
    ]);
    builder.extend_filters(base_window_filters(start_ms, end_ms));
    builder.extend_filters(merchant_filter(&query.merchant_id));
    builder.add_filter(FilterClause::raw(format!(
        "flow_type IN {}",
        static_flow_type_in_sql(OVERVIEW_ERROR_FLOW_TYPES)
    )));
    builder.extend_group_bys(["bucket_ms", "route", "error_code"]);
    builder.add_order_by(OrderClause::asc("bucket_ms"));
    builder.add_order_by(OrderClause::desc("count"));
    builder.set_limit(Some(ERROR_ROW_LIMIT + 1));
    builder
}

/// Fold the grouped rows into per-connector points, failure reasons and routing approaches.
fn aggregate(rows: Vec<GroupRow>) -> TimelineSeries {
    let mut points: BTreeMap<(i64, String, String), TimelinePoint> = BTreeMap::new();
    let mut reasons: BTreeMap<(i64, String, String, String), i64> = BTreeMap::new();
    let mut approaches: BTreeMap<(i64, String, String), i64> = BTreeMap::new();

    for row in rows {
        let count = row.count as i64;
        let point = points
            .entry((row.bucket_ms, row.value.clone(), row.connector.clone()))
            .or_insert_with(|| TimelinePoint {
                bucket_ms: row.bucket_ms,
                value: row.value.clone(),
                connector: row.connector.clone(),
                total: 0,
                success: 0,
                failure: 0,
                pending: 0,
            });
        point.total += count;
        match row.outcome.as_str() {
            "success" => point.success += count,
            "failure" => point.failure += count,
            _ => point.pending += count,
        }

        if row.outcome == "failure" && !row.reason.is_empty() {
            *reasons
                .entry((
                    row.bucket_ms,
                    row.value.clone(),
                    row.connector.clone(),
                    row.reason,
                ))
                .or_default() += count;
        }
        if !row.approach.is_empty() {
            *approaches
                .entry((row.bucket_ms, row.value, row.approach))
                .or_default() += count;
        }
    }

    TimelineSeries {
        points: points.into_values().collect(),
        failure_reasons: reasons
            .into_iter()
            .map(
                |((bucket_ms, value, connector, reason), count)| TimelineFailureReason {
                    bucket_ms,
                    value,
                    connector,
                    reason,
                    count,
                },
            )
            .collect(),
        approaches: approaches
            .into_iter()
            .map(
                |((bucket_ms, value, routing_approach), count)| TimelineApproach {
                    bucket_ms,
                    value,
                    routing_approach,
                    count,
                },
            )
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analytics::models::{AnalyticsRange, AnalyticsRoutingKind};

    fn analytics_query() -> AnalyticsQuery {
        AnalyticsQuery {
            merchant_id: "m_123".to_string(),
            range: AnalyticsRange::D1,
            start_ms: Some(0),
            end_ms: Some(86_400_000),
            page: 1,
            page_size: 20,
            payment_method_type: None,
            payment_method: None,
            card_network: Some("VISA".to_string()),
            card_is_in: None,
            currency: None,
            country: None,
            auth_type: None,
            gateways: Vec::new(),
            routing_kind: AnalyticsRoutingKind::MultiObjective,
        }
    }

    fn row(outcome: &str, reason: &str, approach: &str, count: u64) -> GroupRow {
        GroupRow {
            bucket_ms: 1_000,
            value: "VISA".to_string(),
            connector: "stripe".to_string(),
            outcome: outcome.to_string(),
            reason: reason.to_string(),
            approach: approach.to_string(),
            count,
        }
    }

    #[test]
    fn bucket_size_keeps_each_preset_near_the_target_bar_count() {
        let hour = 60 * MINUTE_MS;
        assert_eq!(bucket_size_ms(0, 15 * MINUTE_MS), MINUTE_MS);
        assert_eq!(bucket_size_ms(0, hour), 2 * MINUTE_MS);
        assert_eq!(bucket_size_ms(0, 12 * hour), 15 * MINUTE_MS);
        assert_eq!(bucket_size_ms(0, 24 * hour), 30 * MINUTE_MS);
        assert_eq!(bucket_size_ms(0, 7 * 24 * hour), 4 * hour);
        assert_eq!(bucket_size_ms(0, 365 * 24 * hour), 24 * hour);
        assert_eq!(bucket_size_ms(10, 10), MINUTE_MS);
    }

    #[test]
    fn rows_fold_into_points_reasons_and_approaches() {
        let series = aggregate(vec![
            row("success", "", "SR_SELECTION_V3_ROUTING", 8),
            row("failure", "Do not honor", "SR_SELECTION_V3_ROUTING", 2),
            row("failure", "", "DEFAULT", 1),
            row("pending", "", "DEFAULT", 3),
        ]);

        assert_eq!(series.points.len(), 1);
        let point = &series.points[0];
        assert_eq!(
            (point.total, point.success, point.failure, point.pending),
            (14, 8, 3, 3)
        );

        assert_eq!(series.failure_reasons.len(), 1);
        assert_eq!(series.failure_reasons[0].reason, "Do not honor");
        assert_eq!(series.failure_reasons[0].count, 2);

        let approaches: Vec<_> = series
            .approaches
            .iter()
            .map(|a| (a.routing_approach.as_str(), a.count))
            .collect();
        assert_eq!(
            approaches,
            vec![("DEFAULT", 4), ("SR_SELECTION_V3_ROUTING", 10)]
        );
    }

    #[test]
    fn the_dimension_column_is_read_from_decisions_and_filters_scope_them() {
        let sql = series_query(
            &analytics_query(),
            TimelineDimension::Currency,
            None,
            (0, 86_400_000),
            1_800_000,
        )
        .sql();
        assert!(sql.contains("argMax(ifNull(currency, ''), created_at_ms) AS dim_value"));
        assert!(sql.contains("dim_value AS value"));
        assert!(sql.contains("card_network = ?"));
        assert!(sql.contains("'routing_hybrid_decision'"));
        assert!(sql.contains("'update_gateway_score_skipped'"));
        assert!(sql.contains("intDiv(decided_at_ms, 1800000) * 1800000 AS bucket_ms"));
    }

    #[test]
    fn the_series_never_parses_details() {
        let sql = series_query(
            &analytics_query(),
            TimelineDimension::Connector,
            None,
            (0, 86_400_000),
            1_800_000,
        )
        .sql();
        assert!(!sql.contains("details"));
        assert!(sql.contains("ifNull(error_message, '')"));
    }

    #[test]
    fn a_result_past_the_limit_keeps_only_complete_buckets() {
        let rows = vec![0_i64, 0, 60, 60, 120, 120];
        assert_eq!(
            complete_buckets(rows.clone(), 6, |bucket| *bucket),
            (rows.clone(), None)
        );
        assert_eq!(
            complete_buckets(rows.clone(), 3, |bucket| *bucket),
            (vec![0, 0], Some(60))
        );
        assert_eq!(
            complete_buckets(rows, 4, |bucket| *bucket),
            (vec![0, 0, 60, 60], Some(120))
        );
    }

    #[test]
    fn the_queries_ask_for_one_row_past_their_limit() {
        fn limit_of(builder: BoundQueryBuilder) -> Option<u64> {
            match builder.into_fragment().binds().last() {
                Some(BindArg::U64(limit)) => Some(*limit),
                _ => None,
            }
        }
        let window = (0, 86_400_000);
        let series = series_query(
            &analytics_query(),
            TimelineDimension::Connector,
            None,
            window,
            1_800_000,
        );
        assert_eq!(limit_of(series), Some(ROW_LIMIT + 1));
        let errors = errors_query(&analytics_query(), window, 1_800_000);
        let sql = errors.sql();
        assert!(sql.contains("any(ifNull(error_message, '')) AS error_message"));
        assert!(sql.contains("GROUP BY bucket_ms, route, error_code ORDER BY"));
        assert_eq!(limit_of(errors), Some(ERROR_ROW_LIMIT + 1));
    }

    #[test]
    fn the_connector_dimension_uses_the_reported_connector() {
        let sql = series_query(
            &analytics_query(),
            TimelineDimension::Connector,
            None,
            (0, 86_400_000),
            1_800_000,
        )
        .sql();
        assert!(sql.contains("connector AS value"));
    }

    #[test]
    fn an_sr_dimension_narrows_the_decisions_only() {
        let builder = series_query(
            &analytics_query(),
            TimelineDimension::Connector,
            Some("ORDER_PAYMENT, CREDIT, CARD, VISA, USD"),
            (0, 86_400_000),
            1_800_000,
        );
        let sql = builder.sql();
        let (decisions, outcomes) = sql.split_once("LEFT JOIN").expect("outcome join");
        assert!(decisions.contains("sr_dimension = ?"));
        assert!(!outcomes.contains("sr_dimension"));
        assert!(!sql.contains("details"));
    }

    #[test]
    fn the_sr_dimension_split_reads_its_column() {
        let sql = series_query(
            &analytics_query(),
            TimelineDimension::SrDimension,
            None,
            (0, 86_400_000),
            1_800_000,
        )
        .sql();
        assert!(sql.contains("argMax(ifNull(sr_dimension, ''), created_at_ms) AS dim_value"));
    }

    #[test]
    fn the_dimensions_query_samples_each_attribute_without_details() {
        let sql = dimensions_query(&analytics_query(), (0, 86_400_000)).sql();
        assert!(sql.contains("sr_dimension AS dimension"));
        assert!(sql.contains(
            "groupUniqArrayIf(6)(assumeNotNull(country), ifNull(country, '') != '') AS country"
        ));
        assert!(sql.contains("'decide_gateway_decision'"));
        assert!(sql.contains("GROUP BY dimension"));
        assert!(!sql.contains("details"));
    }

    fn dimension_row(dimension: &str, payments: u64, networks: &[&str]) -> DimensionRow {
        let values = |list: &[&str]| list.iter().map(|v| v.to_string()).collect::<Vec<_>>();
        DimensionRow {
            dimension: dimension.to_string(),
            payments,
            gateway: values(&["stripe", "adyen"]),
            payment_method: values(&["CARD"]),
            payment_method_type: values(&["CREDIT"]),
            card_network: values(networks),
            currency: values(&["USD"]),
            country: Vec::new(),
            auth_type: values(&["THREE_DS", "NO_THREE_DS"]),
        }
    }

    #[test]
    fn splits_offer_only_attributes_with_more_than_one_value() {
        let found = fold_dimensions(vec![
            dimension_row("ORDER_PAYMENT, CREDIT, CARD, VISA, USD", 90, &["VISA"]),
            dimension_row("ORDER_PAYMENT, CREDIT, CARD, AMEX, USD", 10, &["AMEX"]),
        ]);

        let visa = &found.dimensions[0];
        assert_eq!(visa.payments, 90);
        // Inside one dimension the network is fixed, so it is not a split; auth type varies.
        assert_eq!(
            visa.splits,
            vec![TimelineDimension::Connector, TimelineDimension::AuthType]
        );
        assert_eq!(
            visa.fixed.get("card_network").map(String::as_str),
            Some("VISA")
        );
        assert_eq!(visa.fixed.get("currency").map(String::as_str), Some("USD"));
        assert!(!visa.fixed.contains_key("country"));

        // Across both, the network varies and there are two dimensions to compare; no payment has
        // a country or BIN, so neither is offered.
        assert_eq!(
            found.splits,
            vec![
                TimelineDimension::Connector,
                TimelineDimension::SrDimension,
                TimelineDimension::CardNetwork,
                TimelineDimension::AuthType,
            ]
        );
    }

    #[test]
    fn unknown_dimensions_are_rejected() {
        assert_eq!(
            TimelineDimension::from_query(None),
            Some(TimelineDimension::Connector)
        );
        assert_eq!(
            TimelineDimension::from_query(Some("card_network")),
            Some(TimelineDimension::CardNetwork)
        );
        // Decisions don't record the card BIN, so it isn't a split.
        assert_eq!(TimelineDimension::from_query(Some("card_is_in")), None);
        assert_eq!(
            TimelineDimension::from_query(Some("sr_dimension")),
            Some(TimelineDimension::SrDimension)
        );
        assert_eq!(TimelineDimension::from_query(Some("details")), None);
    }
}
