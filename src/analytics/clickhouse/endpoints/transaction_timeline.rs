use crate::analytics::models::{
    AnalyticsQuery, AnalyticsTransactionTimelineResponse, TimelineDimension,
};
use crate::analytics::service::{format_range, now_ms};
use crate::error::ApiError;

use super::super::metrics::{timeline_health, transaction_timeline};
use super::super::time::effective_window_bounds;

pub async fn load(
    client: &clickhouse::Client,
    query: &AnalyticsQuery,
    dimension: TimelineDimension,
    sr_dimension: Option<&str>,
) -> Result<AnalyticsTransactionTimelineResponse, ApiError> {
    let (start_ms, end_ms) = effective_window_bounds(query);
    let bucket_ms = transaction_timeline::bucket_size_ms(start_ms, end_ms);
    let detection_ms = transaction_timeline::detection_size_ms(start_ms, end_ms);
    let window = (start_ms, end_ms);
    // The SR dimension menu lists every dimension, whatever the page is narrowed to.
    let unfiltered = AnalyticsQuery {
        payment_method_type: None,
        payment_method: None,
        card_network: None,
        card_is_in: None,
        currency: None,
        country: None,
        auth_type: None,
        gateways: Vec::new(),
        ..query.clone()
    };
    let fine = async {
        if detection_ms == bucket_ms {
            return Ok(None);
        }
        let series = (detection_ms, false);
        transaction_timeline::load_series(client, query, dimension, sr_dimension, window, series)
            .await
            .map(Some)
    };

    let (
        (mut series, series_cut),
        fine,
        (mut api_errors, errors_cut),
        dimensions,
        untracked_until_ms,
    ) = futures::try_join!(
        transaction_timeline::load_series(
            client,
            query,
            dimension,
            sr_dimension,
            window,
            (bucket_ms, true)
        ),
        fine,
        transaction_timeline::load_api_errors(client, query, window, bucket_ms),
        transaction_timeline::load_dimensions(client, &unfiltered, window),
        transaction_timeline::load_untracked_until(client, query, window),
    )?;
    // A query that hit its row limit is cut back to its complete buckets, and so is the other.
    let complete_until_ms = series_cut.into_iter().chain(errors_cut).min();
    if let Some(cut_ms) = complete_until_ms {
        series.truncate_at(cut_ms);
        api_errors.retain(|error| error.bucket_ms < cut_ms);
    }
    let end_ms = complete_until_ms.map_or(end_ms, |cut_ms| cut_ms.clamp(start_ms, end_ms));
    // shortcut: past DETECTION_ROW_LIMIT, health judges whole buckets; raise it if merchants hit it.
    let detection = match fine {
        Some((mut fine, None)) => {
            fine.truncate_at(end_ms);
            Some((fine.points, detection_ms))
        }
        _ => None,
    };
    let health = timeline_health::assess(&timeline_health::Input {
        dimension,
        start_ms,
        end_ms,
        bucket_ms,
        now_ms: now_ms(),
        points: &series.points,
        detection: detection
            .as_ref()
            .map_or((series.points.as_slice(), bucket_ms), |(points, size)| {
                (points.as_slice(), *size)
            }),
        failure_reasons: &series.failure_reasons,
        api_errors: &api_errors,
    });

    Ok(AnalyticsTransactionTimelineResponse {
        merchant_id: query.merchant_id.clone(),
        range: format_range(query),
        dimension,
        sr_dimension: sr_dimension.map(str::to_string),
        start_ms,
        end_ms,
        bucket_ms,
        truncated: complete_until_ms.is_some(),
        points: series.points,
        failure_reasons: series.failure_reasons,
        approaches: series.approaches,
        api_errors,
        health,
        untracked_until_ms,
        dimensions: dimensions.dimensions,
        splits: dimensions.splits,
    })
}
