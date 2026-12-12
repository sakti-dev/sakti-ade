//! Production composition for the independently tested Worker adapters.
#[path = "antigravity/mod.rs"]
mod antigravity;
#[path = "codex/mod.rs"]
mod codex;
#[path = "dispatch.rs"]
pub(super) mod dispatch;
#[path = "pi/mod.rs"]
mod pi;

use crate::{harnesses::Harnesses, worker_execution::restricted};
use std::sync::Arc;

pub(super) fn backends(runtime: &Harnesses) -> Vec<dispatch::Backend> {
    use dispatch::Backend;

    let pi_runtime = runtime.clone();
    let restricted_port: restricted::RestrictedPiPort =
        Arc::new(move |run, events, stop, policy| {
            Box::pin(pi::run_managed(
                pi_runtime.clone(),
                run,
                events,
                stop,
                Some(policy),
            ))
        });
    vec![
        Backend {
            capability: Arc::new(|h| restricted::capabilities(pi::capabilities(h))),
            port: restricted::wrap(pi::managed(runtime.clone()), restricted_port),
        },
        Backend {
            capability: Arc::new(codex::capabilities),
            port: codex::managed(runtime.clone()),
        },
        Backend {
            capability: Arc::new(antigravity::capabilities),
            port: antigravity::managed(runtime.clone()),
        },
    ]
}
