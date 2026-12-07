use crate::analytics::models::{
    AnalyticsQuery, AnalyticsTimelineDimensionsResponse, AnalyticsTransactionTimelineResponse,
    TimelineDimension,
};
use crate::analytics::service::format_range;
use crate::error::ApiError;

use super::super::metrics::transaction_timeline;
use super::super::time::effective_window_bounds;

pub async fn load(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    dimension: TimelineDimension,
    sr_dimension: Option<&str>,
) -> Result<AnalyticsTransactionTimelineResponse, ApiError> {
    let (start_ms, end_ms) = effective_window_bounds(query);
    let bucket_ms = transaction_timeline::bucket_size_ms(start_ms, end_ms);
    let window = (start_ms, end_ms);

    let ((mut series, series_cut), (mut api_errors, errors_cut)) = futures::try_join!(
        transaction_timeline::load_series(
            client,
            query,
            dimension,
            sr_dimension,
            window,
            bucket_ms
        ),
        transaction_timeline::load_api_errors(client, query, window, bucket_ms),
    )?;
    // A query that hit its row limit is cut back to its complete buckets, and so is the other.
    let complete_until_ms = series_cut.into_iter().chain(errors_cut).min();
    if let Some(cut_ms) = complete_until_ms {
        series.truncate_at(cut_ms);
        api_errors.retain(|error| error.bucket_ms < cut_ms);
    }

    Ok(AnalyticsTransactionTimelineResponse {
        merchant_id: query.merchant_id.clone(),
        range: format_range(query),
        dimension,
        sr_dimension: sr_dimension.map(str::to_string),
        start_ms,
        end_ms: complete_until_ms.map_or(end_ms, |cut_ms| cut_ms.clamp(start_ms, end_ms)),
        bucket_ms,
        truncated: complete_until_ms.is_some(),
        points: series.points,
        failure_reasons: series.failure_reasons,
        approaches: series.approaches,
        api_errors,
    })
}

pub async fn load_dimensions(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    configured_fields: Vec<String>,
) -> Result<AnalyticsTimelineDimensionsResponse, ApiError> {
    let (start_ms, end_ms) = effective_window_bounds(query);
    let found = transaction_timeline::load_dimensions(client, query, (start_ms, end_ms)).await?;
    Ok(AnalyticsTimelineDimensionsResponse {
        merchant_id: query.merchant_id.clone(),
        range: format_range(query),
        start_ms,
        end_ms,
        configured_fields,
        dimensions: found.dimensions,
        splits: found.splits,
    })
}
