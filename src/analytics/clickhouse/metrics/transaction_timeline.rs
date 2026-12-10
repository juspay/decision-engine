//! The merchant's payments over time, split by one payment attribute and the connector that
//! processed them, with what came of each: the input to the analytics "transaction story".
//!
//! A payment is counted once, in the bucket it was decided in, under the connector `/decide`
//! chose. Each outcome row carries its decision's time, connector and attributes and whether it
//! counts (see `OutcomeStamp`), so payments are counted in one pass over the rows, with no join.
//! Payments before the last unstamped outcome are left out ([`StoryScope::tracked_filter`]).
//!
//! Every story query (here, in `incident_explain` and in `incident_impact`) is a [`StoryQuery`]
//! run over a [`StoryScope`]: the page's filters, SR dimension and window.

use std::collections::{BTreeMap, BTreeSet};

use clickhouse::Row;
use serde::Deserialize;

use crate::analytics::flow::FlowType;
use crate::analytics::models::{
    AnalyticsQuery, TimelineApiError, TimelineApproach, TimelineDimension, TimelineDimensionOption,
    TimelineFailureReason, TimelinePoint,
};
use crate::error::ApiError;

use super::super::common::{
    fetch_all, static_flow_type_in_sql, ALL_DECISION_FLOW_TYPES, DOMAIN_TABLE,
    OVERVIEW_ERROR_FLOW_TYPES, STATIC_ROUTING_APPROACH,
};
use super::super::filters::{analytics_dimension_filters, base_window_filters, merchant_filter};
use super::super::query::{BindArg, BoundQueryBuilder, FilterClause, OrderClause, SqlFragment};
use super::incident_explain::baseline_window;

/// Outcomes land after the decision; this much past the window still counts toward it.
// shortcut: a context can live up to scoring_data.max_ttl_secs (3 days), so an outcome reported
// more than 6h after its decision shows as pending in a window that ended before it; widen this
// to the max TTL if slow payment methods need it, at the cost of reading more for past windows.
const OUTCOME_SLACK_MS: i64 = 6 * 60 * 60 * 1000;

/// Bars per chart the bucket size aims for, and the sizes it picks from.
const TARGET_BUCKETS: i64 = 48;
/// Intervals health is judged at: fine enough that a one-minute outage in a day stands out.
const DETECTION_BUCKETS: i64 = 1_440;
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
const DETECTION_ROW_LIMIT: u64 = 200_000;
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

// ---------------------------------------------------------------------------------------------
// The scope and the query trait every story query shares
// ---------------------------------------------------------------------------------------------

/// What a story query covers: the merchant and the page's filters, the SR dimension, the window.
#[derive(Clone, Copy)]
pub(crate) struct StoryScope<'a> {
    pub query: &'a AnalyticsQuery,
    pub sr_dimension: Option<&'a str>,
    pub window: (i64, i64),
}

/// A transaction-story query: the SQL it runs over a [`StoryScope`] and the rows it reads back.
pub(crate) trait StoryQuery {
    type Row: Row + for<'de> Deserialize<'de>;

    fn build(&self, scope: &StoryScope<'_>) -> BoundQueryBuilder;

    async fn fetch(
        &self,
        client: &clickhouse::Client,
        scope: &StoryScope<'_>,
    ) -> Result<Vec<Self::Row>, ApiError> {
        fetch_all::<Self::Row>(self.build(scope).build(client)).await
    }
}

impl StoryScope<'_> {
    /// The window's decisions and outcomes as rows to sum (`n_decided`, `n_success`, `n_failure`).
    pub(crate) fn payments(&self, columns: &[(&str, &str)], with_impact: bool) -> SqlFragment {
        let (start_ms, end_ms) = self.window;
        let mut filters = base_window_filters(start_ms, end_ms.saturating_add(OUTCOME_SLACK_MS));
        filters.push(FilterClause::gte("decided_at_ms", start_ms));
        filters.push(FilterClause::lte("decided_at_ms", end_ms));
        filters.extend(merchant_filter(&self.query.merchant_id));
        filters.push(FilterClause::raw(format!(
            "flow_type IN {}",
            static_flow_type_in_sql(
                &[
                    ALL_DECISION_FLOW_TYPES,
                    &[FlowType::UpdateGatewayScoreUpdate]
                ]
                .concat()
            )
        )));
        filters.push(FilterClause::raw("payment_id IS NOT NULL"));
        filters.extend(self.story_filters());
        filters.push(self.tracked_filter());
        let predicate = filters
            .iter()
            .map(FilterClause::predicate)
            .collect::<Vec<_>>()
            .join(" AND ");
        let binds: Vec<BindArg> = filters
            .iter()
            .flat_map(|filter| filter.binds().iter().cloned())
            .collect();

        let attributes: String = columns
            .iter()
            .map(|(column, alias)| format!("ifNull({column}, '') AS {alias}, "))
            .collect();
        let impact = if with_impact {
            ", amount, toUInt8(is_smart_retry = 1 AND counted_as = 'success') AS n_recovered"
        } else {
            ""
        };
        SqlFragment::with_binds(
            format!(
                "(SELECT decided_at_ms, {attributes}\
                 ifNull(routing_approach, '') AS approach, decided_gateway AS connector, \
                 toUInt8(flow_type IN {decisions}) AS n_decided, \
                 toInt8(is_smart_retry = 0 AND counted_as = 'success') AS n_success, \
                 toInt8(is_smart_retry = 0 AND counted_as = 'failure') \
                 - toInt8(is_smart_retry = 0 AND reverses_failure = 1) AS n_failure, \
                 {FAILURE_REASON_EXPR} AS outcome_reason{impact} \
                 FROM {DOMAIN_TABLE} WHERE {predicate})",
                decisions = static_flow_type_in_sql(ALL_DECISION_FLOW_TYPES),
            ),
            binds,
        )
    }

    /// The incident's scope widened back to its baseline's start, so one pass reads both.
    pub(crate) fn with_baseline(&self) -> Self {
        let (start_ms, end_ms) = self.window;
        Self {
            window: (baseline_window(start_ms, end_ms).0, end_ms),
            ..*self
        }
    }

    /// `incident`: 1 on a row decided in the incident window, 0 on one in its baseline.
    pub(crate) fn incident_flag(&self) -> String {
        format!("toUInt8(decided_at_ms >= {}) AS incident", self.window.0)
    }

    /// Outcomes in the window reported before outcomes were stamped: no stamp, or the MV's fallback.
    fn untracked_filters(&self) -> Vec<FilterClause> {
        let (start_ms, end_ms) = self.window;
        let mut filters = base_window_filters(start_ms, end_ms.saturating_add(OUTCOME_SLACK_MS));
        filters.extend(merchant_filter(&self.query.merchant_id));
        filters.push(FilterClause::raw(format!(
            "flow_type IN {}",
            static_flow_type_in_sql(&[FlowType::UpdateGatewayScoreUpdate])
        )));
        filters.push(FilterClause::raw(
            "(decided_at_ms = 0 OR decided_at_ms = created_at_ms)",
        ));
        filters
    }

    /// Keeps payments decided after the window's last unstamped outcome, whose outcomes all count.
    fn tracked_filter(&self) -> FilterClause {
        let filters = self.untracked_filters();
        let predicate = filters
            .iter()
            .map(FilterClause::predicate)
            .collect::<Vec<_>>()
            .join(" AND ");
        FilterClause::new(
            format!(
                "decided_at_ms > (SELECT max(created_at_ms) FROM {DOMAIN_TABLE} WHERE {predicate})"
            ),
            filters
                .iter()
                .flat_map(|filter| filter.binds().iter().cloned())
                .collect(),
        )
    }

    /// The merchant's decisions in the window, narrowed by the page's filters and SR dimension.
    fn decision_filters(&self) -> Vec<FilterClause> {
        let (start_ms, end_ms) = self.window;
        let mut filters = base_window_filters(start_ms, end_ms);
        filters.extend(merchant_filter(&self.query.merchant_id));
        filters.push(FilterClause::raw(format!(
            "flow_type IN {}",
            static_flow_type_in_sql(ALL_DECISION_FLOW_TYPES)
        )));
        filters.push(FilterClause::raw("payment_id IS NOT NULL"));
        filters.extend(self.story_filters());
        filters
    }

    /// The page's filters and SR dimension, limited to payments routed by success rate.
    fn story_filters(&self) -> Vec<FilterClause> {
        let mut filters = analytics_dimension_filters(self.query);
        if let Some(sr_dimension) = self.sr_dimension {
            filters.push(FilterClause::eq("sr_dimension", sr_dimension.to_string()));
        }
        filters.push(FilterClause::new(
            "ifNull(routing_approach, '') != ?",
            vec![STATIC_ROUTING_APPROACH.into()],
        ));
        filters
    }
}

// ---------------------------------------------------------------------------------------------
// Series: payments per bucket, value and connector
// ---------------------------------------------------------------------------------------------

/// Payments decided, and routed outcomes counted, in one group. A reversed failure counts -1, so a
/// group's success and failure can be negative; the point they fold into is not.
#[derive(Debug, Clone, Deserialize, Row)]
struct GroupRow {
    bucket_ms: i64,
    value: String,
    connector: String,
    reason: String,
    approach: String,
    decided: u64,
    success: i64,
    failure: i64,
}

struct SeriesQuery {
    dimension: TimelineDimension,
    bucket_ms: i64,
    /// Group by failure reason and routing approach too; health only needs the counts.
    detail: bool,
}

impl StoryQuery for SeriesQuery {
    type Row = GroupRow;

    fn build(&self, scope: &StoryScope<'_>) -> BoundQueryBuilder {
        let bucket_ms = self.bucket_ms;
        let fragment = scope.payments(&[(self.dimension.column(), "dim_value")], false);
        let value_expr = if self.dimension == TimelineDimension::Connector {
            "connector"
        } else {
            "dim_value"
        };

        let mut builder = BoundQueryBuilder::from_fragment(fragment);
        builder.extend_selects([
            format!("intDiv(decided_at_ms, {bucket_ms}) * {bucket_ms} AS bucket_ms"),
            format!("{value_expr} AS value"),
            "connector".to_string(),
            if self.detail {
                "if(n_failure > 0, outcome_reason, '') AS reason"
            } else {
                "'' AS reason"
            }
            .to_string(),
            if self.detail {
                "approach"
            } else {
                "'' AS approach"
            }
            .to_string(),
            "sum(n_decided) AS decided".to_string(),
            "sum(n_success) AS success".to_string(),
            "sum(n_failure) AS failure".to_string(),
        ]);
        builder.add_filter(FilterClause::raw(
            "n_decided = 1 OR n_success != 0 OR n_failure != 0",
        ));
        builder.extend_group_bys(["bucket_ms", "value", "connector"]);
        if self.detail {
            builder.extend_group_bys(["reason", "approach"]);
        }
        builder.add_order_by(OrderClause::asc("bucket_ms"));
        // One row past the limit tells a cut-off result from a complete one.
        builder.set_limit(Some(self.row_limit() + 1));
        builder
    }
}

impl SeriesQuery {
    const fn row_limit(&self) -> u64 {
        if self.detail {
            ROW_LIMIT
        } else {
            DETECTION_ROW_LIMIT
        }
    }
}

pub struct TimelineSeries {
    pub points: Vec<TimelinePoint>,
    pub failure_reasons: Vec<TimelineFailureReason>,
    pub approaches: Vec<TimelineApproach>,
}

impl TimelineSeries {
    /// Fold the grouped rows into per-connector points, failure reasons and routing approaches.
    fn from_rows(rows: Vec<GroupRow>) -> Self {
        let mut points: BTreeMap<(i64, String, String), TimelinePoint> = BTreeMap::new();
        let mut reasons: BTreeMap<(i64, String, String, String), i64> = BTreeMap::new();
        let mut approaches: BTreeMap<(i64, String, String), i64> = BTreeMap::new();

        for row in rows {
            let decided = row.decided as i64;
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
            // `total` holds the payments decided until the point is finished below.
            point.total += decided;
            point.success += row.success;
            point.failure += row.failure;

            if row.failure > 0 && !row.reason.is_empty() {
                *reasons
                    .entry((
                        row.bucket_ms,
                        row.value.clone(),
                        row.connector.clone(),
                        row.reason,
                    ))
                    .or_default() += row.failure;
            }
            if decided > 0 && !row.approach.is_empty() {
                *approaches
                    .entry((row.bucket_ms, row.value, row.approach))
                    .or_default() += decided;
            }
        }
        for point in points.values_mut() {
            point.success = point.success.max(0);
            point.failure = point.failure.max(0);
            // Decided and never reported. An outcome whose decision fell in the next bucket by a
            // few milliseconds would make this negative, so it stops at zero.
            point.pending = (point.total - point.success - point.failure).max(0);
            point.total = point.success + point.failure + point.pending;
        }

        Self {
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

    /// Drops every bucket from `cut_ms` on.
    pub fn truncate_at(&mut self, cut_ms: i64) {
        self.points.retain(|point| point.bucket_ms < cut_ms);
        self.failure_reasons
            .retain(|reason| reason.bucket_ms < cut_ms);
        self.approaches
            .retain(|approach| approach.bucket_ms < cut_ms);
    }
}

/// The series in `bucket_ms` buckets; `detail` adds failure reasons and approaches.
pub async fn load_series(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    dimension: TimelineDimension,
    sr_dimension: Option<&str>,
    window: (i64, i64),
    (bucket_ms, detail): (i64, bool),
) -> Result<(TimelineSeries, Option<i64>), ApiError> {
    let scope = StoryScope {
        query,
        sr_dimension,
        window,
    };
    let series = SeriesQuery {
        dimension,
        bucket_ms,
        detail,
    };
    let rows = series.fetch(client, &scope).await?;
    let (rows, cut_ms) = complete_buckets(rows, series.row_limit(), |row| row.bucket_ms);
    Ok((TimelineSeries::from_rows(rows), cut_ms))
}

#[derive(Debug, Clone, Deserialize, Row)]
struct UntrackedRow {
    until_ms: i64,
}

/// The last outcome in the window reported before outcomes were stamped.
struct UntrackedQuery;

impl StoryQuery for UntrackedQuery {
    type Row = UntrackedRow;

    fn build(&self, scope: &StoryScope<'_>) -> BoundQueryBuilder {
        let mut builder = BoundQueryBuilder::new(DOMAIN_TABLE);
        builder.add_select("max(created_at_ms) AS until_ms");
        builder.extend_filters(scope.untracked_filters());
        builder
    }
}

/// Payments decided up to this time are left out of the story; None when every outcome is stamped.
pub async fn load_untracked_until(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    window: (i64, i64),
) -> Result<Option<i64>, ApiError> {
    let scope = StoryScope {
        query,
        sr_dimension: None,
        window,
    };
    let rows = UntrackedQuery.fetch(client, &scope).await?;
    Ok(rows
        .first()
        .map(|row| row.until_ms)
        .filter(|until_ms| *until_ms > 0))
}

// ---------------------------------------------------------------------------------------------
// Dimensions: the merchant's SR dimensions and the splits worth offering
// ---------------------------------------------------------------------------------------------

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

/// Per SR dimension: its payments, and up to [`VALUE_SAMPLE`] distinct values of each attribute.
struct DimensionsQuery;

impl StoryQuery for DimensionsQuery {
    type Row = DimensionRow;

    fn build(&self, scope: &StoryScope<'_>) -> BoundQueryBuilder {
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
        builder.extend_filters(scope.decision_filters());
        builder.add_group_by("dimension");
        builder.add_order_by(OrderClause::desc("payments"));
        builder.set_limit(Some(DIMENSION_LIMIT));
        builder
    }
}

/// The SR dimensions in a window and the splits worth offering across all of them.
pub struct TimelineDimensions {
    pub dimensions: Vec<TimelineDimensionOption>,
    pub splits: Vec<TimelineDimension>,
}

impl TimelineDimensions {
    fn from_rows(rows: Vec<DimensionRow>) -> Self {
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
                splits: Self::splits_for(|split| row.values(split).len()),
            });
        }
        let dimension_count = rows.len();
        let splits = Self::splits_for(|split| match split {
            TimelineDimension::SrDimension => dimension_count,
            _ => union.get(split.column()).map_or(0, BTreeSet::len),
        });
        Self { dimensions, splits }
    }

    /// The splits worth offering: connector always, and every attribute with more than one value.
    fn splits_for(values: impl Fn(TimelineDimension) -> usize) -> Vec<TimelineDimension> {
        TimelineDimension::ALL
            .into_iter()
            .filter(|split| match split {
                TimelineDimension::Connector => true,
                _ => values(*split) > 1,
            })
            .collect()
    }
}

pub async fn load_dimensions(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    window: (i64, i64),
) -> Result<TimelineDimensions, ApiError> {
    let scope = StoryScope {
        query,
        sr_dimension: None,
        window,
    };
    let rows = DimensionsQuery.fetch(client, &scope).await?;
    Ok(TimelineDimensions::from_rows(rows))
}

// ---------------------------------------------------------------------------------------------
// API errors: requests the routing API rejected, per bucket
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize, Row)]
struct ErrorRow {
    bucket_ms: i64,
    route: String,
    error_code: String,
    error_message: String,
    count: u64,
}

/// Rejected requests carry no decision, so they are bucketed by when they arrived and only the
/// merchant filter applies.
struct ApiErrorsQuery {
    bucket_ms: i64,
}

impl StoryQuery for ApiErrorsQuery {
    type Row = ErrorRow;

    fn build(&self, scope: &StoryScope<'_>) -> BoundQueryBuilder {
        let bucket_ms = self.bucket_ms;
        let (start_ms, end_ms) = scope.window;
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
        builder.extend_filters(merchant_filter(&scope.query.merchant_id));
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
}

pub async fn load_api_errors(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    window: (i64, i64),
    bucket_ms: i64,
) -> Result<(Vec<TimelineApiError>, Option<i64>), ApiError> {
    let scope = StoryScope {
        query,
        sr_dimension: None,
        window,
    };
    let rows = ApiErrorsQuery { bucket_ms }.fetch(client, &scope).await?;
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

// ---------------------------------------------------------------------------------------------
// Buckets
// ---------------------------------------------------------------------------------------------

/// The bucket size for a window: the smallest step that keeps the chart near `TARGET_BUCKETS`.
pub fn bucket_size_ms(start_ms: i64, end_ms: i64) -> i64 {
    step_for(start_ms, end_ms, TARGET_BUCKETS)
}

/// The interval health is judged at: near `DETECTION_BUCKETS` per window, one minute at most.
pub fn detection_size_ms(start_ms: i64, end_ms: i64) -> i64 {
    step_for(start_ms, end_ms, DETECTION_BUCKETS)
}

fn step_for(start_ms: i64, end_ms: i64, target: i64) -> i64 {
    let span = end_ms.saturating_sub(start_ms).max(1);
    BUCKET_STEPS_MS
        .iter()
        .copied()
        .find(|step| span / step <= target)
        .unwrap_or(24 * 60 * MINUTE_MS)
}

/// Drops the bucket cut off at `limit` and everything after it; returns that bucket's start.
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
