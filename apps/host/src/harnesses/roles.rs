//! Plan answers, inventory and independent verdicts do not inherit Worker
//! authority. Do not infer a safe adapter from an ACP version, a read-only
//! checkout, cancelled permission requests or a prompt instruction.
pub(crate) fn codemode_ready(agent_id: &str) -> Result<(), sakti_runtime_contract::RunErrorCode> {
    match agent_id {
        "pi" | "codex" | "mistral-vibe" => Ok(()),
        _ => Err(sakti_runtime_contract::RunErrorCode::PolicyUnsupported),
    }
}

use super::{catalog::Observation, disk, launch, registry::Record};
use sakti_protocol::AgentAvailability;
use sakti_runtime_contract::{RunErrorCode as E, RunPurpose, RunRequest};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
pub(super) enum Route {
    Plan,
    Verify,
    Onboarding,
    Subagent,
    Assessment,
    Worker,
}

impl Route {
    pub(super) fn admit(
        request: &RunRequest,
        record: &Record,
        grant: Option<&super::toolkits::Grant>,
    ) -> Result<Option<Self>, E> {
        let session = grant.and_then(|g| g.review_session());
        if session.is_some() && !grant.is_some_and(|g| g.bound_codemode(request)) {
            return Err(E::PolicyUnsupported);
        }
        let role = match request.purpose {
            RunPurpose::Verify if session == Some("verify") => Self::Verify,
            RunPurpose::Subagent if session == Some("subagent") => Self::Subagent,
            RunPurpose::Proposal | RunPurpose::Specify if session == Some("assessment") => {
                Self::Assessment
            }
            RunPurpose::Plan if request.cwd == request.data_dir.join("plan-cwd") => Self::Plan,
            RunPurpose::Verify
                if grant.is_none_or(|g| g.is_snapshot() || g.is_codemode())
                    && request.history.is_empty()
                    && request.cwd
                        == request
                            .data_dir
                            .join(format!("verify-{}", request.attempt_id)) =>
            {
                Self::Verify
            }
            RunPurpose::Onboarding
                if grant.is_none_or(|g| g.is_codemode())
                    && (grant.is_some_and(|g| g.is_continuity_onboarding())
                        || request.cwd
                            == request
                                .data_dir
                                .join(format!("onboarding-{}", request.attempt_id))) =>
            {
                Self::Onboarding
            }
            RunPurpose::Subagent
                if grant.is_some_and(|g| g.is_subagent() || g.is_codemode())
                    && request.history.is_empty()
                    && request.cwd
                        == request
                            .data_dir
                            .join(format!("subagent-{}", request.attempt_id)) =>
            {
                Self::Subagent
            }
            RunPurpose::Worker
                if grant.is_some_and(|g| g.is_codemode())
                    && request.cwd
                        == request
                            .data_dir
                            .join(format!("worker-{}", request.attempt_id))
                    && matches!(
                        (record.key(), record.version.as_str()),
                        ("pi", "0.0.36") | ("codex", "2.14.0") | ("mistral-vibe", "3.2.1")
                    ) =>
            {
                Self::Worker
            }
            RunPurpose::Worker | RunPurpose::Onboarding | RunPurpose::Subagent => {
                return Err(E::PolicyUnsupported);
            }
            RunPurpose::Plan | RunPurpose::Verify => return Err(E::PolicyUnsupported),
            _ => return Ok(None),
        };
        // AGY 1.5.29 cannot attest local tool suppression. Never start it as a
        // read-only model, even for a legacy frozen selection or a test peer.
        // Codex uses stock `app-server` with a read-only sandbox and a fresh,
        // role-scoped tool grant.
        if !cfg!(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )) || (record.key() != "pi"
            && !matches!(
                (record.key(), record.version.as_str()),
                ("mistral-vibe", "3.2.1") | ("codex", "2.14.0")
            ))
        {
            return Err(E::PolicyUnsupported);
        }
        private_empty(&request.cwd)?;
        Ok(Some(role))
    }
}

pub(crate) fn private_empty(cwd: &Path) -> Result<(), E> {
    let meta = cwd.symlink_metadata().map_err(|_| E::PolicyUnsupported)?;
    if !meta.is_dir()
        || meta.mode() & 0o077 != 0
        || meta.uid() != unsafe { libc::geteuid() }
        || cwd.canonicalize().as_deref().ok() != Some(cwd)
        || fs::read_dir(cwd)
            .map_err(|_| E::PolicyUnsupported)?
            .next()
            .is_some()
    {
        return Err(E::PolicyUnsupported);
    }
    Ok(())
}

// No provider switching or retry after a role-specific launch. An explicit
// probe is an executable *binding*, not a reason to trust an arbitrary peer.
pub(super) fn candidates(
    root: &Path,
    record: &Record,
    role: Option<Route>,
) -> Result<Vec<PathBuf>, E> {
    if role.is_none() && !matches!(record.key(), "pi" | "codex") {
        return Ok(launch::candidates(root, record));
    }
    let base = root.join("harnesses").join(record.key());
    let mut paths = if matches!(role, Some(Route::Worker)) && record.key() == "mistral-vibe" {
        // Read version and digest from one manifest instance. No ambient ACP/PATH
        // candidate may replace the managed binary the Worker inventory admitted.
        let active: super::installation::Active =
            disk::read(&base.join("active.json"), 16384).map_err(|_| E::Unavailable)?;
        if serde_json::to_value(&active)
            .ok()
            .is_none_or(|v| v["version"] != record.version.as_str())
        {
            return Err(E::PolicyUnsupported);
        }
        vec![active.checked(&base, record).ok_or(E::Unavailable)?]
    } else if record.key() == "pi" {
        vec![super::providers::pi::rpc_program()?]
    } else if record.key() == "codex" {
        super::providers::codex::candidates(root, record)
    } else {
        launch::candidates(root, record)
    };
    match disk::read::<Observation>(
        &base.join(super::catalog::probe_file(record.key())),
        128 * 1024,
    ) {
        Ok(probe) => {
            if matches!(role, Some(Route::Worker))
                && record.key() == "mistral-vibe"
                && !paths.contains(&probe.executable)
            {
                // Captain can probe the user's installed CLI. The Worker uses
                // its independently verified managed executable and ACP handshake.
                return Ok(paths);
            }
            if record.key() == "pi" && !paths.contains(&probe.executable) {
                // Replacing a configured Pi path invalidates the old observation.
                return Ok(paths);
            }
            if probe.descriptor.agent_id != record.key()
                || Some(probe.fingerprint) != Observation::fingerprint(&probe.executable)
                || !paths.contains(&probe.executable)
            {
                return Err(E::Unavailable);
            }
            match probe.descriptor.availability {
                AgentAvailability::Unsupported => return Err(E::PolicyUnsupported),
                AgentAvailability::Unavailable => return Err(E::AuthRequired),
                AgentAvailability::Available => {}
            }
            paths = vec![probe.executable];
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(E::Unavailable),
    }
    paths.truncate(1);
    Ok(paths)
}

// Bind the executable actually prepared, not merely a provider label or
// version string. Never persist the private paths or credential environment.
pub(super) fn runtime(record: &Record, paths: &[&Path]) -> Result<String, E> {
    let mut hash = Sha256::new();
    hash.update(b"sakti.plan.runtime.v1");
    hash.update(record.key().as_bytes());
    hash.update(record.version.as_bytes());
    for path in paths {
        let path = path.canonicalize().map_err(|_| E::Unavailable)?;
        let stamp = Observation::fingerprint(&path).ok_or(E::Unavailable)?;
        hash.update(serde_json::to_vec(&(path, stamp)).map_err(|_| E::Unavailable)?);
    }
    Ok(format!("{:x}", hash.finalize()))
}

/// Reuse the strict launcher's installation/observation checks on the blocking inventory lane.
pub(crate) fn worker_available(h: &super::Harnesses, id: &str) -> bool {
    if !cfg!(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )) {
        return false;
    }
    let Some(rec) = super::registry::get(id) else {
        return false;
    };
    let root = h.root();
    matches!(id, "pi" | "codex" | "mistral-vibe")
        && candidates(&root, rec, Some(Route::Worker)).is_ok_and(|paths| !paths.is_empty())
}
