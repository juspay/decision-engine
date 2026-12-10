use std::sync::Arc;

use crate::app::APP_STATE;
use crate::tenant::GlobalAppState;

use crate::custom_extractors::Json;
use axum::routing::get;
use hyper::StatusCode;

///
/// Function for registering routes that is specifically handling the health apis
///
pub fn serve() -> axum::Router<Arc<GlobalAppState>> {
    axum::Router::new()
        .route("/", get(health))
        .route("/ready", get(ready))
}

#[derive(serde::Serialize, Debug)]
pub struct HealthRespPayload {
    pub message: String,
}

/// '/health` API handler`
pub async fn health() -> Json<HealthRespPayload> {
    crate::logger::debug!("Health was called");
    Json(HealthRespPayload {
        message: "Health is good".into(),
    })
}

/// '/health/ready` API handler`
pub async fn ready() -> (StatusCode, Json<HealthRespPayload>) {
    let app_state = APP_STATE.get().expect("GlobalAppState not set");
    let app_ready = app_state.is_ready();
    crate::logger::debug!("Readiness check was called");

    if app_ready {
        (
            StatusCode::OK,
            Json(HealthRespPayload {
                message: "Up".into(),
            }),
        )
    } else {
        (
            StatusCode::BAD_REQUEST,
            Json(HealthRespPayload {
                message: "Down".into(),
            }),
        )
    }
}
