//! Production composition for the strict Code Mode Worker adapters.
#[path = "dispatch.rs"]
pub(super) mod dispatch;

use crate::{
    harnesses::{Harnesses, pi_configured},
    worker_execution::SlotController,
};
use std::sync::Arc;

pub(crate) async fn configured_models() -> Result<
    (
        [(axum::http::HeaderName, &'static str); 1],
        axum::Json<Vec<sakti_protocol::AgentModel>>,
    ),
    axum::http::StatusCode,
> {
    tokio::task::spawn_blocking(pi_configured::inventory)
        .await
        .map(|models| {
            (
                [(axum::http::header::CACHE_CONTROL, "no-store")],
                axum::Json(models),
            )
        })
        .map_err(|_| axum::http::StatusCode::SERVICE_UNAVAILABLE)
}

pub(super) fn backends(runtime: &Harnesses, slots: Arc<SlotController>) -> Vec<dispatch::Backend> {
    use dispatch::Backend;

    let port = crate::workers::codemode::worker_port(runtime.clone(), slots);
    let strict = |id: &'static str| Backend {
        capability: Arc::new(move |h| crate::workers::codemode::capabilities(h, id)),
        port: port.clone(),
    };
    vec![strict("pi"), strict("codex"), strict("mistral-vibe")]
}
