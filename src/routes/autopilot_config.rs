//! Admin-only API for a merchant's autopilot config (`AUTOPILOT_CONFIG_<merchant>`).

use crate::custom_extractors::{Json, MerchantFromPath};
use crate::error::RouteError;
use crate::generics::MeshError;
use crate::routes::merchant_account_config::remove_from_legacy_autopilot_flag;
use crate::routes::scoring_data_ttl::ensure_merchant_exists;
use crate::types::service_configuration::{self, Autopilot, AutopilotConfig};
use serde::Serialize;

// These requests name no payment.
crate::impl_api_event_payload!(AutopilotConfig);

/// The merchant's stored config. A bound left out of it falls back to `[sr_auto_calibration]`.
#[derive(Debug, Serialize)]
pub struct AutopilotConfigResponse {
    pub merchant_id: String,
    /// The stored row; `null` when the merchant has none.
    pub config: Option<AutopilotConfig>,
}

fn response(merchant_id: &str, config: Option<AutopilotConfig>) -> AutopilotConfigResponse {
    AutopilotConfigResponse {
        merchant_id: merchant_id.to_string(),
        config,
    }
}

/// `GET /admin/merchant-account/:merchant_id/autopilot`
pub async fn get_autopilot_config(
    MerchantFromPath(merchant): MerchantFromPath,
) -> Result<Json<AutopilotConfigResponse>, RouteError> {
    ensure_merchant_exists(&merchant).await?;
    let stored = service_configuration::get::<Autopilot>(&merchant)
        .await
        .map_err(RouteError::internal)?;
    Ok(Json(response(merchant.as_str(), stored)))
}

/// `PUT /admin/merchant-account/:merchant_id/autopilot`: replaces the whole row, so a bound left out
/// goes back to `[sr_auto_calibration]`.
pub async fn set_autopilot_config(
    MerchantFromPath(merchant): MerchantFromPath,
    Json(body): Json<AutopilotConfig>,
) -> Result<Json<AutopilotConfigResponse>, RouteError> {
    ensure_merchant_exists(&merchant).await?;
    body.validate().map_err(RouteError::bad_request)?;
    service_configuration::upsert::<Autopilot>(&merchant, &body)
        .await
        .map_err(RouteError::internal)?;
    // Not one transaction: if this fails the row is saved and already wins over the flag, so a
    // retry is safe.
    remove_from_legacy_autopilot_flag(merchant.as_str())
        .await
        .map_err(RouteError::internal)?;
    Ok(Json(response(merchant.as_str(), Some(body))))
}

/// `DELETE /admin/merchant-account/:merchant_id/autopilot`: removes the row, so autopilot stops for
/// the merchant. A repeat DELETE succeeds.
pub async fn delete_autopilot_config(
    MerchantFromPath(merchant): MerchantFromPath,
) -> Result<Json<AutopilotConfigResponse>, RouteError> {
    ensure_merchant_exists(&merchant).await?;
    service_configuration::delete::<Autopilot>(&merchant)
        .await
        .map(|_| ())
        .or_else(|error| {
            // No row is fine: DELETE is idempotent.
            if matches!(
                error.downcast_ref::<MeshError>(),
                Some(MeshError::NoRowstoDelete)
            ) {
                Ok(())
            } else {
                Err(RouteError::internal(error))
            }
        })?;
    remove_from_legacy_autopilot_flag(merchant.as_str())
        .await
        .map_err(RouteError::internal)?;
    Ok(Json(response(merchant.as_str(), None)))
}
