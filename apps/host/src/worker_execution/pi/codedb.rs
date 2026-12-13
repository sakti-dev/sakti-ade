//! Pi 0.99.0 filters its registry by --tools *before* setActiveTools.
//! Only the explicit built-in stdio connector and this Host module may load.
use super::launch::{protected, read};
use crate::{
    harnesses::codedb::{SERVER_NAME, worker_server},
    lifecycle_contract::PermissionMode,
    worker_execution::{WorkerRun, native_resume::evidence::Unique},
};
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs, io::Write, os::unix::fs::OpenOptionsExt, path::Path};
use tokio::process::Command;

const POLICY: E = E::PolicyUnsupported;
const EXTENSION: &str = include_str!("codedb.mjs");
const BASE: [&str; 4] = ["read", "bash", "edit", "write"];
const CORE: [&str; 5] = [
    "codedb_context",
    "codedb_explain",
    "codedb_callpath",
    "codedb_list_dir",
    "codedb_status",
];
const OPTIONAL: [&str; 5] = [
    "codedb_search",
    "codedb_symbol",
    "codedb_callers",
    "codedb_outline",
    "codedb_read",
];

fn effective(tool: &str) -> String {
    format!("mcp__{SERVER_NAME}__{tool}")
}

fn allowed() -> Vec<String> {
    BASE.map(String::from)
        .into_iter()
        .chain(CORE.into_iter().chain(OPTIONAL).map(effective))
        .collect()
}

// The admitted Full Access policy permits exactly one optional Host surface,
// not arbitrary extensions. Bind its implementation, allowlist and scope, not
// transient index availability. The existing policy still binds model/mode.
pub(super) fn policy(run: &WorkerRun, base: [u8; 32]) -> [u8; 32] {
    if run.permission_mode != PermissionMode::FullAccess {
        return base;
    }
    Sha256::new()
        .chain_update(b"sakti.pi.optional-codedb.v1\0")
        .chain_update(base)
        .chain_update(EXTENSION)
        .chain_update(allowed().join(","))
        .chain_update(run.cwd.as_os_str().as_encoded_bytes())
        .finalize()
        .into()
}

pub(super) struct Profile {
    pub(super) command: String,
    config: Vec<u8>,
}

impl Profile {
    pub(super) fn prepare(run: &WorkerRun, home: &Path, store: Option<&Path>) -> Option<Self> {
        if run.permission_mode != PermissionMode::FullAccess {
            return None;
        }
        let server = worker_server(&run.data_root, &run.cwd)?;
        if !server.command.is_absolute() {
            return None;
        }
        let command = server.command.to_str()?.to_owned();
        // Pi expands leading home references in stdio args. Never reinterpret
        // an opaque argument or send replacement characters to the launcher.
        let args = server
            .args
            .iter()
            .map(|s| {
                s.to_str()
                    .filter(|arg| *arg != "~" && !arg.starts_with("~/"))
            })
            .collect::<Option<Vec<_>>>()?;
        let session = store.map(|dir| dir.join("session"));
        let config = serde_json::to_vec(&json!({
            "name": SERVER_NAME, "command": command, "args": args,
            "cwd": run.cwd.to_str()?, "session": session,
            "base": BASE, "core": CORE, "optional": OPTIONAL,
        }))
        .ok()?;
        if config.len() > 64 * 1024 {
            return None;
        }
        let profile = Self { command, config };
        for (name, bytes) in profile.files() {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(home.join(name))
                .ok()?
                .write_all(bytes)
                .ok()?;
        }
        profile.verify(home).ok()?;
        Some(profile)
    }

    fn files(&self) -> [(&'static str, &[u8]); 2] {
        [
            ("codedb.json", &self.config),
            ("codedb.mjs", EXTENSION.as_bytes()),
        ]
    }

    pub(super) fn verify(&self, home: &Path) -> Result<(), E> {
        if !protected(home, 0o700)?.is_dir() || !protected(&home.join("agent"), 0o700)?.is_dir() {
            return Err(POLICY);
        }
        for (name, bytes) in self.files() {
            let file = home.join(name);
            if !protected(&file, 0o600)?.is_file()
                || read(&file, bytes.len() as u64).as_deref() != Some(bytes)
            {
                return Err(POLICY);
            }
        }
        // A file-configured server would override the extension. Project
        // resources are independently disabled by --no-approve.
        for name in ["agent/mcp.json", "codedb-active"] {
            absent(&home.join(name))?;
        }
        Ok(())
    }
}

fn absent(path: &Path) -> Result<(), E> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(POLICY),
    }
}

pub(super) fn configure(cmd: &mut Command, home: &Path, profile: Option<&Profile>) {
    cmd.arg("--tools");
    if profile.is_some() {
        cmd.arg(allowed().join(","))
            .args(["--extension", "builtin:mcp", "--extension"])
            .arg(home.join("codedb.mjs"));
    } else {
        cmd.arg(BASE.join(","));
    }
}

#[derive(Default)]
pub(super) struct Tools(BTreeSet<String>);

impl Tools {
    // Pi emits a delta (or no system message at all) when a transcript is
    // restored. Only replay declarations from the already verified owned file.
    pub(super) fn prior(dir: &Path) -> Result<Self, E> {
        let path = dir.join("session");
        if !protected(&path, 0o600)?.is_file() {
            return Err(POLICY);
        }
        let bytes = read(&path, 8 * 1024 * 1024).ok_or(POLICY)?;
        let rows = bytes.strip_suffix(b"\n").ok_or(POLICY)?;
        let mut tools = Self::default();
        for line in rows.split(|b| *b == b'\n') {
            let Unique(row) = serde_json::from_slice(line).map_err(|_| POLICY)?;
            if row["type"] == "message" && row["message"]["role"] == "system" {
                tools.apply(&row["message"])?;
            }
        }
        Ok(tools)
    }

    pub(super) fn apply(&mut self, system: &Value) -> Result<(), E> {
        let allow = allowed();
        for field in ["toolsRemoved", "toolsAdded"] {
            let Some(entries) = system.get(field) else {
                continue;
            };
            for tool in entries.as_array().ok_or(POLICY)? {
                let name = tool["name"].as_str().ok_or(POLICY)?;
                if field == "toolsRemoved" {
                    if !self.0.remove(name) {
                        return Err(POLICY);
                    }
                } else if !allow.iter().any(|n| n == name) || !self.0.insert(name.to_owned()) {
                    return Err(POLICY);
                }
            }
        }
        Ok(())
    }

    pub(super) fn check(&self, home: &Path, session: &str, registered: bool) -> Result<(), E> {
        if !BASE.iter().all(|name| self.0.contains(*name)) {
            return Err(POLICY);
        }
        let path = home.join("codedb-active");
        if self.0.len() == BASE.len() {
            return if registered { absent(&path) } else { Ok(()) };
        }
        // Neither a previous transcript nor a partial registry is evidence
        // that the switched runtime actually activated the tools this turn.
        if !registered
            || !CORE.iter().all(|name| self.0.contains(&effective(name)))
            || !protected(&path, 0o600)?.is_file()
        {
            return Err(POLICY);
        }
        let bytes = read(&path, 4096).ok_or(POLICY)?;
        let Unique(proof) = serde_json::from_slice(&bytes).map_err(|_| POLICY)?;
        if proof != json!({"session":session,"tools":self.0}) {
            return Err(POLICY);
        }
        Ok(())
    }

    pub(super) fn permits(&self, name: &Value) -> bool {
        name.as_str().is_some_and(|s| self.0.contains(s))
    }
}

// Pi reports connection failures as fire-and-forget UI messages. This is
// never permission to answer a dialog or to relay diagnostics to the user.
pub(super) fn diagnostic(v: &Value) -> bool {
    if v["type"] != "extension_ui_request"
        || v["method"] != "notify"
        || !v["id"]
            .as_str()
            .is_some_and(|s| uuid::Uuid::parse_str(s).is_ok())
        || v.as_object().is_none_or(|o| o.len() != 5)
    {
        return false;
    }
    let Some(message) = v["message"].as_str() else {
        return false;
    };
    (v["notifyType"] == "warning"
        && message.starts_with("MCP servers need attention:\n  codedb: failed: ")
        && message.ends_with("\nRun /mcp to fix."))
        || (v["notifyType"] == "error" && message.starts_with("MCP failed to load: "))
}
