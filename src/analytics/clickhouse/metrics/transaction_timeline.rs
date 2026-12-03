//! The merchant's payments over time, split by one payment attribute and the connector that
//! processed them, with what came of each: the input to the analytics "transaction story".
//!
//! A payment is counted once, in the bucket it was first decided in, under the connector its
//! latest reported outcome names (falling back to the decided connector while none is reported).

use std::collections::BTreeMap;

use clickhouse::Row;
use serde::Deserialize;

use crate::analytics::flow::FlowType;
use crate::analytics::models::{
    AnalyticsQuery, TimelineApiError, TimelineApproach, TimelineDimension, TimelineFailureReason,
    TimelinePoint,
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

pub struct TimelineSeries {
    pub points: Vec<TimelinePoint>,
    pub failure_reasons: Vec<TimelineFailureReason>,
    pub approaches: Vec<TimelineApproach>,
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
    window: (i64, i64),
    bucket_ms: i64,
) -> Result<TimelineSeries, ApiError> {
    let client = super::super::guard::spilling_join(client);
    let rows =
        fetch_all::<GroupRow>(series_query(query, dimension, window, bucket_ms).build(&client))
            .await?;
    Ok(aggregate(rows))
}

pub async fn load_api_errors(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    window: (i64, i64),
    bucket_ms: i64,
) -> Result<Vec<TimelineApiError>, ApiError> {
    let rows = fetch_all::<ErrorRow>(errors_query(query, window, bucket_ms).build(client)).await?;
    Ok(rows
        .into_iter()
        .map(|row| TimelineApiError {
            bucket_ms: row.bucket_ms,
            route: row.route,
            error_code: row.error_code,
            error_message: row.error_message,
            count: row.count as i64,
        })
        .collect())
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

fn series_query(
    query: &AnalyticsQuery,
    dimension: TimelineDimension,
    (start_ms, end_ms): (i64, i64),
    bucket_ms: i64,
) -> BoundQueryBuilder {
    let mut decision_filters = base_window_filters(start_ms, end_ms);
    decision_filters.extend(merchant_filter(&query.merchant_id));
    decision_filters.push(FilterClause::raw(format!(
        "flow_type IN {}",
        static_flow_type_in_sql(ALL_DECISION_FLOW_TYPES)
    )));
    decision_filters.push(FilterClause::raw("payment_id IS NOT NULL"));
    decision_filters.extend(analytics_dimension_filters(query));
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

    let dimension_column = dimension.column();
    let decisions = format!(
        "SELECT assumeNotNull(payment_id) AS pid, \
         min(created_at_ms) AS decided_at_ms, \
         argMax(ifNull(gateway, ''), created_at_ms) AS decided_gateway, \
         argMax(ifNull({dimension_column}, ''), created_at_ms) AS dim_value, \
         argMax(ifNull(routing_approach, ''), created_at_ms) AS approach \
         FROM {DOMAIN_TABLE} WHERE {decision_predicate} GROUP BY pid"
    );
    let outcomes = format!(
        "SELECT assumeNotNull(payment_id) AS pid, \
         argMax(upper(ifNull(status, '')), created_at_ms) AS outcome_status, \
         argMax(ifNull(gateway, ''), created_at_ms) AS outcome_gateway, \
         argMax({FAILURE_REASON_EXPR}, created_at_ms) AS outcome_reason \
         FROM {DOMAIN_TABLE} WHERE {outcome_predicate} GROUP BY pid"
    );
    // Unmatched LEFT JOIN columns come back as '' (join_use_nulls is off), which reads as pending.
    let joined = format!(
        "(SELECT d.decided_at_ms AS decided_at_ms, d.dim_value AS dim_value, d.approach AS approach, \
         if(o.outcome_gateway != '', o.outcome_gateway, d.decided_gateway) AS connector, \
         o.outcome_status AS outcome_status, o.outcome_reason AS outcome_reason \
         FROM ({decisions}) AS d LEFT JOIN ({outcomes}) AS o ON d.pid = o.pid)"
    );

    let success_in = status_in_sql(&txn_success_states());
    let failure_in = status_in_sql(&txn_failure_states());
    let value_expr = if dimension == TimelineDimension::Connector {
        "connector"
    } else {
        "dim_value"
    };

    let mut builder = BoundQueryBuilder::from_fragment(SqlFragment::with_binds(joined, binds));
    builder.extend_selects([
        format!("intDiv(decided_at_ms, {bucket_ms}) * {bucket_ms} AS bucket_ms"),
        format!("{value_expr} AS value"),
        "connector".to_string(),
        format!(
            "multiIf(outcome_status IN {success_in}, 'success', \
             outcome_status IN {failure_in}, 'failure', 'pending') AS outcome"
        ),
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
    builder.set_limit(Some(ROW_LIMIT));
    builder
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
        "ifNull(error_message, '') AS error_message".to_string(),
        "count() AS count".to_string(),
    ]);
    builder.extend_filters(base_window_filters(start_ms, end_ms));
    builder.extend_filters(merchant_filter(&query.merchant_id));
    builder.add_filter(FilterClause::raw(format!(
        "flow_type IN {}",
        static_flow_type_in_sql(OVERVIEW_ERROR_FLOW_TYPES)
    )));
    builder.extend_group_bys(["bucket_ms", "route", "error_code", "error_message"]);
    builder.add_order_by(OrderClause::asc("bucket_ms"));
    builder.add_order_by(OrderClause::desc("count"));
    builder.set_limit(Some(ERROR_ROW_LIMIT));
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
            (0, 86_400_000),
            1_800_000,
        )
        .sql();
        assert!(!sql.contains("details"));
        assert!(sql.contains("ifNull(error_message, '')"));
    }

    #[test]
    fn the_connector_dimension_uses_the_reported_connector() {
        let sql = series_query(
            &analytics_query(),
            TimelineDimension::Connector,
            (0, 86_400_000),
            1_800_000,
        )
        .sql();
        assert!(sql.contains("connector AS value"));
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
        assert_eq!(TimelineDimension::from_query(Some("details")), None);
    }
}
