//! Plan answers, inventory and independent verdicts do not inherit Worker
//! authority. Do not infer a safe adapter from an ACP version, a read-only
//! checkout, cancelled permission requests or a prompt instruction.
use super::{catalog_view::Observation, disk, launch, registry::Record};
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
}

impl Route {
    pub(super) fn admit(
        request: &RunRequest,
        record: &Record,
        grant: Option<&super::toolkits::Grant>,
    ) -> Result<Option<Self>, E> {
        let role = match request.purpose {
            RunPurpose::Plan if request.cwd == request.data_dir.join("plan-cwd") => Self::Plan,
            RunPurpose::Verify
                if grant.is_none_or(super::toolkits::Grant::is_snapshot)
                    && request.history.is_empty()
                    && request.cwd
                        == request
                            .data_dir
                            .join(format!("verify-{}", request.attempt_id)) =>
            {
                Self::Verify
            }
            RunPurpose::Plan | RunPurpose::Verify => return Err(E::PolicyUnsupported),
            _ => return Ok(None),
        };
        // AGY 1.5.29 cannot attest local tool suppression. Never start it as a
        // read-only model, even for a legacy frozen selection or a test peer.
        // Codex uses its direct stock `app-server` role runner with a stripped
        // bundled model catalog, disabled tool features, and read-only sandbox.
        if !cfg!(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )) || !matches!(
            (record.key(), record.version.as_str()),
            ("pi", "0.0.36") | ("mistral-vibe", "3.2.1") | ("codex", "2.14.0")
        ) {
            return Err(E::PolicyUnsupported);
        }
        private_empty(&request.cwd)?;
        Ok(Some(role))
    }
}

pub(super) fn private_empty(cwd: &Path) -> Result<(), E> {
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
    if role.is_none() {
        return Ok(launch::candidates(root, record));
    }
    let base = root.join("harnesses").join(record.key());
    let mut paths = if record.key() == "pi" {
        // Ignore alternate ACP_BIN/PATH candidates: only the checked active
        // bridge understands the Host's exact native command wrapper.
        let active = disk::read::<super::installation::Active>(&base.join("active.json"), 16384)
            .map_err(|_| E::Unavailable)?;
        vec![active.checked(&base, record).ok_or(E::Unavailable)?]
    } else if record.key() == "codex" {
        super::providers::codex::candidates(root, record)
    } else {
        launch::candidates(root, record)
    };
    match disk::read::<Observation>(&base.join("probe.json"), 128 * 1024) {
        Ok(probe) => {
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
