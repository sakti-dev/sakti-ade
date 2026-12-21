//! Production composition for the strict Code Mode Worker adapters.
#[path = "dispatch.rs"]
pub(super) mod dispatch;

use crate::{
    harnesses::{Harnesses, pi_configured},
    worker_execution::SlotController,
};
use std::sync::Arc;

pub(super) fn native_gate(
    runtime: Harnesses,
    slots: Arc<SlotController>,
) -> crate::worker_execution::native_resume::Gate {
    use crate::harnesses::{codex_worker_checkpoint, pi_worker_checkpoint, vibe_worker_checkpoint};
    use crate::worker_execution::native_resume::{Gate, Registration};
    let register = |agent, verified| {
        let slots = slots.clone();
        Registration {
            agent,
            mode: crate::lifecycle_contract::PermissionMode::FullAccess,
            verified,
            port: Arc::new(move |host, store| {
                crate::workers::codemode::native_worker_port(host, slots.clone(), store)
            }),
        }
    };
    Gate::with_registrations(
        runtime,
        vec![
            register("pi", pi_worker_checkpoint),
            register("codex", codex_worker_checkpoint),
            register("mistral-vibe", vibe_worker_checkpoint),
        ],
    )
}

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
