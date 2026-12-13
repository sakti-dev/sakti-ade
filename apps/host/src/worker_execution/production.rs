//! Production composition for the independently tested Worker adapters.
#[path = "antigravity/mod.rs"]
mod antigravity;
#[path = "codex/mod.rs"]
mod codex;
#[path = "dispatch.rs"]
pub(super) mod dispatch;
#[path = "pi/mod.rs"]
mod pi;
#[path = "vibe.rs"]
mod vibe;

use crate::{
    harnesses::Harnesses,
    lifecycle_contract::PermissionMode,
    worker_execution::{native_resume::Registration, restricted},
};
use std::sync::Arc;

// Candidate pairs stay compile-checked together. Enrollment is a separate,
// deliberately empty allowlist: fixture peers and local credential generations
// do not prove managed restart, account continuity or approval parity.
fn candidates() -> [Registration; 6] {
    use PermissionMode::{AcceptEdits, AskForApproval, FullAccess};
    let pi = |mode| Registration {
        agent: "pi",
        mode,
        verified: pi::native_verified,
        port: pi::native_port,
    };
    [
        Registration {
            agent: "codex",
            mode: FullAccess,
            verified: codex::native_verified,
            port: codex::native_port,
        },
        Registration {
            agent: "antigravity",
            mode: FullAccess,
            verified: antigravity::native_verified,
            port: antigravity::native_port,
        },
        Registration {
            agent: "mistral-vibe",
            mode: FullAccess,
            verified: vibe::native_verified,
            port: vibe::native_port,
        },
        pi(FullAccess),
        pi(AskForApproval),
        pi(AcceptEdits),
    ]
}

pub(super) fn native_registrations() -> Vec<Registration> {
    const APPROVED: &[(&str, PermissionMode)] = &[];
    candidates()
        .into_iter()
        .filter(|entry| APPROVED.contains(&(entry.agent, entry.mode)))
        .collect()
}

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

#[cfg(test)]
#[path = "native_tests.rs"]
mod native_tests;
