// Shared synchronous, side-effect-free view used by legacy Agents DB callbacks as well
// as Harnesses. Never advertise readiness just because an executable is on PATH.
use sakti_protocol::{AgentAvailability, AgentCatalog, AgentDescriptor};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
pub(super) struct Observation {
    pub executable: PathBuf,
    pub fingerprint: (u64, u64, i64, i64),
    pub descriptor: AgentDescriptor,
}
impl Observation {
    pub fn fingerprint(path: &Path) -> Option<(u64, u64, i64, i64)> {
        let m = fs::metadata(path).ok()?;
        (m.is_file() && m.mode() & 0o111 != 0)
            .then(|| (m.dev(), m.ino(), m.ctime(), m.ctime_nsec()))
    }
}
pub(super) fn probe_file(key: &str) -> &str {
    if key == "pi" {
        "native-probe.json"
    } else {
        "probe.json"
    }
}

fn observation(root: &Path, key: &str) -> Option<Observation> {
    // The callers supply a built-in registry key, never a request path.
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(root.join("harnesses").join(key).join(probe_file(key)))
        .ok()?;
    let m = file.metadata().ok()?;
    if !m.is_file() || m.len() > 128 * 1024 {
        return None;
    }
    let o: Observation = serde_json::from_reader(file.take(128 * 1024)).ok()?;
    (o.descriptor.agent_id == key && Some(o.fingerprint) == Observation::fingerprint(&o.executable))
        .then_some(o)
}

/// Preflight writes a verified, unavailable observation only for AuthRequired.
/// A missing/stale observation is not evidence that an account logged out.
pub(crate) fn requires_auth(root: &Path, key: &str) -> bool {
    matches!(key, "pi" | "mistral-vibe" | "codex")
        && observation(root, key)
            .is_some_and(|o| o.descriptor.availability == AgentAvailability::Unavailable)
}

pub(crate) fn catalog(root: &Path) -> AgentCatalog {
    #[derive(Deserialize)]
    struct Row {
        id: String,
        name: String,
    }
    #[derive(Deserialize)]
    struct Registry {
        agents: Vec<Row>,
    }
    let registry: Registry = serde_json::from_str(include_str!(
        "../../../../contracts/agents/registry-baseline.json"
    ))
    .expect("frozen registry");
    let agents = registry
        .agents
        .into_iter()
        .map(|r| {
            let key = r.id.trim_end_matches("-acp");
            let obs = observation(root, key).map(|o| o.descriptor);
            obs.unwrap_or_else(|| AgentDescriptor {
                agent_id: key.into(),
                name: r.name,
                availability: AgentAvailability::Unavailable,
                models: vec![],
                options: vec![],
            })
        })
        .collect();
    AgentCatalog { agents }
}
