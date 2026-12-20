//! Admin-only API for a merchant's autopilot config (`AUTOPILOT_CONFIG_<merchant>`).

use crate::custom_extractors::{Json, MerchantFromPath};
use crate::error::RouteError;
use crate::generics::MeshError;
use crate::routes::merchant_account_config::remove_from_legacy_autopilot_flag;
use crate::routes::scoring_data_ttl::ensure_merchant_exists;
use crate::sr_auto_calibration::{bounds_in_use, BoundsInUse};
use crate::types::service_configuration::{self, Autopilot, AutopilotConfig};
use serde::Serialize;

// These requests name no payment.
crate::impl_api_event_payload!(AutopilotConfig);

/// The merchant's stored config, and the bounds calibration actually uses.
#[derive(Debug, Serialize)]
pub struct AutopilotConfigResponse {
    pub merchant_id: String,
    /// The stored row; `null` when the merchant has none.
    pub config: Option<AutopilotConfig>,
    /// Each bound after falling back to `[sr_auto_calibration]`, then the built-in default.
    pub bounds_in_use: BoundsInUse,
}

fn response(
    merchant_id: &str,
    config: Option<AutopilotConfig>,
) -> Result<AutopilotConfigResponse, RouteError> {
    let global = &super::global_config()?.sr_auto_calibration;
    Ok(AutopilotConfigResponse {
        merchant_id: merchant_id.to_string(),
        bounds_in_use: bounds_in_use(global, &config.clone().unwrap_or_default()),
        config,
    })
}

/// `GET /admin/merchant-account/:merchant_id/autopilot`
pub async fn get_autopilot_config(
    MerchantFromPath(merchant): MerchantFromPath,
) -> Result<Json<AutopilotConfigResponse>, RouteError> {
    ensure_merchant_exists(&merchant).await?;
    let stored = service_configuration::get::<Autopilot>(&merchant)
        .await
        .map_err(RouteError::internal)?;
    Ok(Json(response(merchant.as_str(), stored)?))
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
    remove_from_legacy_autopilot_flag(merchant.as_str())
        .await
        .map_err(RouteError::internal)?;
    Ok(Json(response(merchant.as_str(), Some(body))?))
}

/// `DELETE /admin/merchant-account/:merchant_id/autopilot`: removes the row, so autopilot stops for
/// the merchant. A repeat DELETE succeeds.
pub async fn delete_autopilot_config(
    MerchantFromPath(merchant): MerchantFromPath,
) -> Result<Json<AutopilotConfigResponse>, RouteError> {
    ensure_merchant_exists(&merchant).await?;
    match service_configuration::delete::<Autopilot>(&merchant).await {
        Err(error)
            if !matches!(
                error.downcast_ref::<MeshError>(),
                Some(MeshError::NoRowstoDelete)
            ) =>
        {
            Err(RouteError::internal(error))
        }
        _ => Ok(()),
    }?;
    remove_from_legacy_autopilot_flag(merchant.as_str())
        .await
        .map_err(RouteError::internal)?;
    Ok(Json(response(merchant.as_str(), None)?))
}
