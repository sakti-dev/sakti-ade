//! Production composition for the independently tested Worker adapters.
#[path = "../../harnesses/providers/antigravity/worker/mod.rs"]
mod antigravity;
#[path = "../../harnesses/providers/codex/worker/mod.rs"]
mod codex;
#[path = "dispatch.rs"]
pub(super) mod dispatch;
#[path = "../../harnesses/providers/pi/worker/mod.rs"]
mod pi;
#[path = "../../harnesses/providers/vibe/worker/mod.rs"]
mod vibe;

pub(crate) use pi::configured_models;

use crate::{
    harnesses::Harnesses,
    lifecycle_contract::PermissionMode,
    worker_execution::{native_resume::Registration, restricted},
};
use std::sync::Arc;

// The conformance matrix can select a managed candidate independently of
// production enrollment.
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
    #[cfg(test)]
    if let Some(case) = crate::worker_execution::conformance::LIVE.get() {
        if case.agent == "codex" && case.codex_login && case.mode == PermissionMode::FullAccess {
            return vec![codex_login()];
        }
        if case.agent == "mistral-vibe"
            && case.vibe_keyring
            && case.mode == PermissionMode::FullAccess
        {
            return vec![vibe_keyring()];
        }
        return candidates()
            .into_iter()
            .filter(|entry| entry.agent == case.agent.as_str() && entry.mode == case.mode)
            .collect();
    }
    candidates()
        .into_iter()
        .filter_map(|entry| match (entry.agent, entry.mode) {
            ("codex", PermissionMode::FullAccess) => Some(codex_login()),
            ("mistral-vibe", PermissionMode::FullAccess) => Some(vibe_keyring()),
            ("pi", PermissionMode::FullAccess) => Some(Registration {
                verified: pi::configured_native_verified,
                ..entry
            }),
            _ => None,
        })
        .collect()
}

fn codex_login() -> Registration {
    Registration {
        agent: "codex",
        mode: PermissionMode::FullAccess,
        verified: codex::login_verified,
        port: codex::login_port,
    }
}

fn vibe_keyring() -> Registration {
    Registration {
        agent: "mistral-vibe",
        mode: PermissionMode::FullAccess,
        verified: vibe::keyring_verified,
        port: vibe::keyring_port,
    }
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

// This module is mounted only by Services in the actual Host binary. Use its
// *unit-test executable*, not a runtime switch in the shipping executable.
#[cfg(test)]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "private subprocess of the opt-in native resume matrix"]
async fn conformance_host() {
    if std::env::var("SAKTI_NATIVE_CHILD").as_deref() != Ok("live-v1") {
        return;
    }
    crate::worker_execution::conformance::arm();
    tracing_subscriber::fmt()
        .json()
        .with_writer(std::io::stderr)
        .init();
    tracing::info!(event = "conformance_armed");
    let storage = crate::config::storage_paths().expect("conformance Host storage paths");
    crate::run(storage.data)
        .await
        .expect("conformance Host failed");
}
