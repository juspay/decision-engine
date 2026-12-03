use crate::analytics::models::{
    AnalyticsQuery, AnalyticsTransactionTimelineResponse, TimelineDimension,
};
use crate::analytics::service::format_range;
use crate::error::ApiError;

use super::super::metrics::transaction_timeline;
use super::super::time::effective_window_bounds;

pub async fn load(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    dimension: TimelineDimension,
) -> Result<AnalyticsTransactionTimelineResponse, ApiError> {
    let (start_ms, end_ms) = effective_window_bounds(query);
    let bucket_ms = transaction_timeline::bucket_size_ms(start_ms, end_ms);
    let window = (start_ms, end_ms);

    let (series, api_errors) = futures::try_join!(
        transaction_timeline::load_series(client, query, dimension, window, bucket_ms),
        transaction_timeline::load_api_errors(client, query, window, bucket_ms),
    )?;

    Ok(AnalyticsTransactionTimelineResponse {
        merchant_id: query.merchant_id.clone(),
        range: format_range(query),
        dimension,
        start_ms,
        end_ms,
        bucket_ms,
        points: series.points,
        failure_reasons: series.failure_reasons,
        approaches: series.approaches,
        api_errors,
    })
}
