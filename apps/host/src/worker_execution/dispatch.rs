//! Compose Worker-only adapters. No fallback, provider probe or read-only RunPort.
#[path = "capabilities.rs"]
mod capabilities;

use crate::{
    builds::git,
    harnesses::Harnesses,
    lifecycle_contract::PermissionMode,
    work_slices::{store::uuid, trees},
    worker_execution::{
        WorkerPort, WorkerRun, managed_port,
        native_resume::{Gate, Registration},
    },
    worker_runtime_contract::{Mode, Resume},
};
pub(crate) use capabilities::{CapabilityProbe, router};
use capabilities::{Inventory, VIBE, VIBE_VERSION};
use sakti_runtime_contract::{DispatchState, RunErrorCode as Code, RunFailure};
use std::{fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt, sync::Arc};
use tokio::task::spawn_blocking;

pub(crate) struct Backend {
    pub capability: CapabilityProbe,
    pub port: WorkerPort,
}

type Select = Arc<dyn Fn(&WorkerRun) -> Result<WorkerPort, Code> + Send + Sync>;

/// Both routes consult the same pinned inventory, including the Vibe ledger.
/// A native factory is not itself evidence that this installation is ready.
pub(crate) fn ports(
    harnesses: Harnesses,
    backends: Vec<Backend>,
    registrations: Vec<Registration>,
) -> Result<(WorkerPort, Gate), String> {
    let lookup = selector(harnesses.clone(), backends);
    let legacy = legacy_port(lookup.clone());
    let gate = Gate::registered(
        harnesses,
        registrations,
        Arc::new(move |run| lookup(run).map(drop)),
    )?;
    Ok((legacy, gate))
}

#[allow(dead_code, reason = "Legacy standalone capability and adapter callers")]
pub(crate) fn managed_port_with_backends(
    harnesses: Harnesses,
    backends: Vec<Backend>,
) -> WorkerPort {
    legacy_port(selector(harnesses, backends))
}

fn selector(harnesses: Harnesses, backends: Vec<Backend>) -> Select {
    let vibe = managed_port(harnesses.clone());
    let (probes, ports): (Vec<_>, Vec<_>) = backends
        .into_iter()
        .map(|backend| (backend.capability, backend.port))
        .unzip();
    let inventory = Inventory::new(harnesses, probes);
    Arc::new(move |run| select(&inventory, &ports, &vibe, run))
}

fn legacy_port(lookup: Select) -> WorkerPort {
    Arc::new(move |run, events, stop| {
        let lookup = lookup.clone();
        Box::pin(async move {
            let pre = |code| RunFailure {
                code,
                dispatch: DispatchState::NotDispatched,
            };
            if *stop.borrow() || stop.has_changed().is_err() || events.is_closed() {
                return Err(pre(Code::Cancelled));
            }
            let (port, run) = spawn_blocking(move || {
                let port = lookup(&run)?;
                Ok::<_, Code>((port, run))
            })
            .await
            .map_err(|_| pre(Code::Unavailable))?
            .map_err(pre)?;
            if *stop.borrow() || stop.has_changed().is_err() || events.is_closed() {
                return Err(pre(Code::Cancelled));
            }
            // Preserve the original request, stop, acknowledgements and dispatch
            // evidence. Never turn a provider error into another run.
            port(run, events, stop).await
        })
    })
}

fn select(
    inventory: &Inventory,
    ports: &[WorkerPort],
    vibe: &WorkerPort,
    run: &WorkerRun,
) -> Result<WorkerPort, Code> {
    let id = &run.selection.configuration.agent_id;
    let requested = match run.permission_mode {
        PermissionMode::AskForApproval => Mode::AskForApproval,
        PermissionMode::AcceptEdits => Mode::AcceptEdits,
        PermissionMode::FullAccess => Mode::FullAccess,
    };
    let rows = inventory.extra()?;
    let (descriptor, port) = if id == VIBE {
        if requested != Mode::FullAccess {
            return Err(Code::PolicyUnsupported);
        }
        (inventory.vibe()?, vibe)
    } else {
        let (index, info) = rows
            .into_iter()
            .enumerate()
            .find(|(_, info)| &info.agent_id == id)
            .ok_or(Code::PolicyUnsupported)?;
        (info, &ports[index])
    };
    let policy = descriptor
        .modes
        .iter()
        .find(|m| m.mode == requested)
        .ok_or(Code::PolicyUnsupported)?;
    if policy.pending_action_resume == Resume::NoPendingAction
        && (run.answer.is_some() || run.checkpoint.is_some())
    {
        return Err(Code::PolicyUnsupported);
    }
    if !descriptor.ready || descriptor.blocker.as_deref() == Some("store_unavailable") {
        return Err(Code::Unavailable);
    }
    if !valid(run) {
        return Err(Code::UnsupportedConfiguration);
    }
    if id == VIBE && !pinned_vibe(run) {
        return Err(Code::Unavailable);
    }
    Ok(port.clone())
}

// Status reports the ledger version. Verify the active manifest also names that
// version. worker_turn reopens it, checks root, path, operation and executable
// hash, then verifies the live ACP identity and effective mode.
fn pinned_vibe(run: &WorkerRun) -> bool {
    let base = run.data_root.join("harnesses/mistral-vibe");
    if git::exact(&base).is_err() {
        return false;
    }
    let Ok(file) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(base.join("active.json"))
    else {
        return false;
    };
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 16384)
    {
        return false;
    }
    serde_json::from_reader::<_, serde_json::Value>(file.take(16385))
        .is_ok_and(|m| m["version"] == VIBE_VERSION)
}

fn canonical(id: &str) -> bool {
    uuid(id).as_deref() == Some(id)
}

fn slice_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn valid(run: &WorkerRun) -> bool {
    let attempt = &run.attempt;
    let build = &run.build;
    let slice = &run.slice;
    let spec = &run.specification;
    let selection = &run.selection;
    let config = &selection.configuration;
    let content = &spec.content;

    // Match the ledger's bounded inputs before any provider builds its prompt.
    canonical(&run.operation_id)
        && canonical(&build.mission_id)
        && canonical(&build.build_id)
        && canonical(&attempt.attempt_id)
        && canonical(&attempt.project_id)
        && build.build_id == attempt.build_id
        && build.mission_id == spec.mission_id
        && build.spec_revision != 0
        && build.spec_revision == spec.revision
        && spec.source_turn_id.as_deref().is_none_or(canonical)
        && slice.id == attempt.slice_id
        && slice.project_id == attempt.project_id
        && slice_id(&slice.id)
        && !slice.title.trim().is_empty()
        && slice.title.len() <= 128
        && !slice.objective.trim().is_empty()
        && slice.objective.len() <= 2048
        && slice.depends_on.len() <= 32
        && slice
            .depends_on
            .iter()
            .all(|id| slice_id(id) && id != &slice.id)
        && !content.markdown.trim().is_empty()
        && content.markdown.len() <= 48 * 1024
        && content.projects.len() <= 8
        && content
            .projects
            .iter()
            .all(|p| canonical(&p.project_id) && p.markdown.len() <= 16 * 1024)
        && serde_json::to_vec(content).is_ok_and(|bytes| bytes.len() <= 64 * 1024)
        && selection.profile_id.as_deref().is_none_or(canonical)
        && crate::lifecycle_contract::valid_worker(config)
        && (run.follow_up.is_some()
            || slice
                .worker
                .as_ref()
                .is_none_or(|declared| selection.profile_id.is_none() && declared == config))
        && run
            .checkpoint
            .as_deref()
            .is_none_or(|v| v.len() <= 4096 && !v.trim().is_empty())
        && run
            .answer
            .as_ref()
            .is_none_or(|a| canonical(&a.permission_id) && run.checkpoint.is_some())
        && git::exact(&run.data_root).is_ok()
        && run.cwd.as_os_str()
            == trees::path(&run.data_root, &build.mission_id, &attempt.attempt_id).as_os_str()
        && git::exact(&run.cwd).is_ok()
        && run.cwd.is_dir()
}
