use axum::{Json, Router, routing::get};
use sakti_protocol::{HEALTH_PATH, HealthResponse};

pub(crate) fn router() -> Router {
    Router::new().route(HEALTH_PATH, get(|| async { Json(HealthResponse::ready()) }))
}
