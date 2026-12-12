use std::{
    env, fs,
    path::{Path, PathBuf},
};

use sakti_protocol::{AgentAvailability, AgentCatalog, AgentDescriptor};

const MANAGED_VIBE: &str = "harnesses/mistral-vibe/3.2.1/.venv/bin/vibe-acp";

#[derive(Clone)]
pub(super) struct Discovery {
    pub(super) vibe: PathBuf,
    pub(super) search: Vec<PathBuf>,
}

impl Discovery {
    pub(super) fn from_env(root: &Path) -> Self {
        // Keep in step with plan::vibe::Harness::new: PATH never selects Vibe.
        let vibe = env::var_os("SAKTI_VIBE_ACP_BIN")
            .map_or_else(|| root.join(MANAGED_VIBE), PathBuf::from);
        let search = env::var_os("PATH")
            .map(|path| {
                env::split_paths(&path)
                    .filter(|p| p.is_absolute())
                    .collect()
            })
            .unwrap_or_default();
        Self { vibe, search }
    }

    pub(super) fn catalog(&self) -> AgentCatalog {
        let mut agents = Vec::new();
        for (id, name, command) in [
            ("claude-code", "Claude Code", "claude"),
            ("codex", "Codex", "codex"),
        ] {
            if self.search.iter().any(|dir| executable(&dir.join(command))) {
                agents.push(descriptor(id, name, AgentAvailability::Unsupported));
            }
        }
        let availability = if self.vibe.is_absolute() && executable(&self.vibe) {
            AgentAvailability::Available
        } else {
            AgentAvailability::Unavailable
        };
        agents.push(descriptor("mistral-vibe", "Mistral Vibe", availability));
        AgentCatalog { agents }
    }
}

fn descriptor(id: &str, name: &str, availability: AgentAvailability) -> AgentDescriptor {
    AgentDescriptor {
        agent_id: id.to_owned(),
        name: name.to_owned(),
        availability,
        // No verified model/option selector on the managed ACP adapter.
        models: Vec::new(),
        options: Vec::new(),
    }
}

fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}
