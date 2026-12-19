//! Only the integrator's tested Pi composition may opt into the bridge.
//! A provider session cannot resume a suspended Pi tool. Never pass an old
//! answer to a newly started session, even when the next call looks identical.
#[path = "../../../harnesses/providers/pi/worker/permissions.rs"]
pub(crate) mod pi;

use super::{WorkerEvent, WorkerPort, WorkerRun};
use crate::{
    lifecycle_contract::PermissionMode,
    worker_runtime_contract::{
        Enforcement, Mode, ModeCapability, PermissionProof, PiRestriction, ProviderCapability,
        Resume,
    },
};
use sakti_runtime_contract::{DispatchState, RunErrorCode, RunFailure};
use sha2::{Digest, Sha256};
use std::{future::Future, pin::Pin, sync::Arc};
use tokio::sync::{mpsc, watch};

pub(crate) const SCHEMA: &str = include_str!("../../../../sql/migrations/011-permissions.sql");

pub(crate) type RestrictedPiPort = Arc<
    dyn Fn(
            WorkerRun,
            mpsc::Sender<WorkerEvent>,
            watch::Receiver<bool>,
            PiRestriction,
        ) -> Pin<Box<dyn Future<Output = Result<(), RunFailure>> + Send>>
        + Send
        + Sync,
>;

// Only the bridge can construct this. No authority based on display text.
#[derive(Debug)]
pub(crate) struct Builtin {
    proof: PermissionProof,
    summary: String,
    edit: bool,
}

impl Builtin {
    pub(super) fn parts(self, mode: PermissionMode) -> Option<(PermissionProof, String)> {
        (!self.edit || mode == PermissionMode::AcceptEdits).then_some((self.proof, self.summary))
    }
}

pub(super) fn context(run: &WorkerRun, directory: &str) -> Option<String> {
    let data = serde_json::to_vec(&(
        "sakti.pi.action.v1",
        &run.build,
        &run.attempt,
        &run.operation_id,
        &run.selection,
        run.permission_mode,
        &run.cwd,
        directory,
        &run.checkpoint,
        &run.slice,
    ))
    .ok()?;
    Some(format!("{:x}", Sha256::digest(data)))
}

pub(crate) fn capabilities(mut base: ProviderCapability) -> ProviderCapability {
    if base.agent_id == "pi"
        && (base.ready && base.blocker.is_none()
            || !base.ready && base.blocker.as_deref() == Some("runtime_unavailable"))
        && matches!(base.modes.as_slice(), [full] if full.mode == Mode::FullAccess
            && matches!(full.enforcement, Enforcement::Native | Enforcement::NativeWithHostBridge)
            && full.restart_on_change && full.pending_action_resume == Resume::NoPendingAction)
    {
        let modes = [Mode::AskForApproval, Mode::AcceptEdits].map(|mode| ModeCapability {
            mode,
            enforcement: Enforcement::HostBridge,
            restart_on_change: true,
            pending_action_resume: Resume::RequiresFreshApproval,
        });
        let _ = base.modes.splice(..0, modes);
    }
    base
}

fn unsupported() -> RunFailure {
    RunFailure {
        code: RunErrorCode::PolicyUnsupported,
        dispatch: DispatchState::NotDispatched,
    }
}

pub(crate) fn wrap(full_access: WorkerPort, restricted: RestrictedPiPort) -> WorkerPort {
    Arc::new(move |run, events, stop| {
        if run.permission_mode == PermissionMode::FullAccess {
            return full_access(run, events, stop);
        }
        let port = restricted.clone();
        Box::pin(async move {
            if run.selection.configuration.agent_id != "pi"
                || run.checkpoint.is_some()
                || run.answer.is_some()
                || super::stopping(&stop)
            {
                return Err(unsupported());
            }
            pi::serve(port, run, events, stop).await
        })
    })
}
