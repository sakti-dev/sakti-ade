//! Full Access Vibe Worker profile. Mounted beside worker_rpc::acp, so the
//! production and candidate exchanges use exactly one descriptor projection.
use super::super::codedb::{SERVER_NAME, WorkerServer, worker_server};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tokio::process::Command;

// Vibe 3.2.1 _mcp_naming.mcp_tool_config_name filters on server + "_" +
// remote name, not on the raw remote name or the programmatic group name.
// No globs: the server may advertise fewer tools than this ceiling.
pub(crate) const TOOLS: &[&str] = &[
    "read_file",
    "edit",
    "write_file",
    "bash",
    "codedb_codedb_context",
    "codedb_codedb_explain",
    "codedb_codedb_callpath",
    "codedb_codedb_list_dir",
    "codedb_codedb_status",
    "codedb_codedb_search",
    "codedb_codedb_symbol",
    "codedb_codedb_callers",
    "codedb_codedb_outline",
    "codedb_codedb_read",
];

const GUIDANCE: &str = "Use CodeDB first for navigation in this worktree: codedb_codedb_context, \
    codedb_codedb_explain, codedb_codedb_callpath, codedb_codedb_list_dir, codedb_codedb_status. \
    If cold, stale or unavailable, continue with direct reads and scoped literal search in bash. ";

pub(crate) fn guided(text: &str) -> String {
    // Optional guidance must not push a previously valid turn over its limit.
    if text.len() + GUIDANCE.len() <= 256 * 1024 {
        format!("{GUIDANCE}{text}")
    } else {
        text.to_owned()
    }
}

fn registration(server: WorkerServer) -> Option<Value> {
    if !server.command.is_absolute() {
        return None;
    }
    let command = server.command.to_str()?;
    let args = server
        .args
        .iter()
        .map(|arg| arg.to_str())
        .collect::<Option<Vec<_>>>()?;
    if command.contains('\0') || args.iter().any(|a| a.contains('\0')) {
        return None;
    }
    Some(json!({"type":"stdio","name":SERVER_NAME,"command":command,"args":args,"env":[]}))
}

// A standard ACP mcpCapabilities response does NOT prove any of these:
//   * stdio without setsid (mcp 2.3.0 requests a new session);
//   * direct MCP tools (the unified harness makes them programmatic-only);
//   * exclusion of additional servers from higher-priority config layers.
// Keep the safe default until a reviewed pin passes all three. Neither the
// project, a launch variable nor a peer assertion can change this decision.
// Evidence and acceptance procedure: tests/codedb_vibe_fixtures/README.md.
fn supported(version: &str) -> bool {
    const CONFORMANT_PINS: &[&str] = &[];
    CONFORMANT_PINS.contains(&version)
}

pub(crate) fn select(root: &Path, cwd: &Path, version: &str) -> Option<Value> {
    #[cfg(test)]
    let controlled = fixture::server(root, cwd);
    #[cfg(not(test))]
    let controlled: Option<WorkerServer> = None;

    if controlled.is_none() && !supported(version) {
        return None;
    }
    // The production launcher already rejects .vibe and .agents. Treat
    // unreadable ancestors and dangling links as unsafe too; an empty
    // VIBE_MCP_SERVERS would *merge*, not erase lower-priority sources.
    if cwd.ancestors().any(|dir| {
        [".vibe", ".agents", ".env", ".mcp.json"]
            .iter()
            .any(|name| {
                !matches!(fs::symlink_metadata(dir.join(name)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            })
    }) {
        return None;
    }
    registration(controlled.or_else(|| worker_server(root, cwd))?)
}

// Called only after the usual private home, credential and no-MCP baseline
// have been selected. Return the exact ACP value for this process, never
// reconstruct it from a subsequently changed filesystem or provider reply.
pub(crate) fn prepare(
    command: &mut Command,
    home: &Path,
    root: &Path,
    cwd: &Path,
    version: &str,
) -> Option<Value> {
    let server = select(root, cwd, version)?;
    command
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME")
        .env("PYTHONNOUSERSITE", "1")
        .env("PYTHONSAFEPATH", "1")
        .env_remove("MISTRAL_VIBE_SESSION_ROOT")
        .env("VIBE_ENABLE_MCP", "true")
        .env("VIBE_ENABLED_TOOLS", json!(TOOLS).to_string())
        .env("VIBE_DISABLED_TOOLS", r#"["grep"]"#)
        .env("VIBE_EXPERIMENTAL_ENABLE_MISTRAL_MCP_CONNECTOR", "false")
        .env(
            "VIBE_EXPERIMENTAL_ENABLE_DOCUMENT_LIBRARY_CONNECTOR",
            "false",
        )
        .env("VIBE_DISABLED_PLUGINS", r#"["herdr"]"#);
    Some(server)
}

#[cfg(test)]
#[allow(dead_code, reason = "Only joined Host tests arm a controlled endpoint")]
pub(crate) mod fixture {
    use super::*;
    use std::{collections::BTreeSet, path::PathBuf, sync::Mutex};

    // Scoped in this test process only. No marker file, arbitrary command,
    // subprocess flag or environment activation, even in a test Host.
    type Scope = (PathBuf, PathBuf);
    static ARMED: Mutex<BTreeSet<Scope>> = Mutex::new(BTreeSet::new());

    pub(crate) struct Guard(Scope);

    impl Drop for Guard {
        fn drop(&mut self) {
            ARMED.lock().unwrap().remove(&self.0);
        }
    }

    pub(crate) fn arm(root: &Path, cwd: &Path) -> Guard {
        let key = (root.to_owned(), cwd.to_owned());
        assert!(ARMED.lock().unwrap().insert(key.clone()));
        Guard(key)
    }

    pub(super) fn server(root: &Path, cwd: &Path) -> Option<WorkerServer> {
        ARMED
            .lock()
            .unwrap()
            .contains(&(root.to_owned(), cwd.to_owned()))
            .then(|| WorkerServer {
                command: root.join("test bridge"),
                args: vec![cwd.as_os_str().to_owned(), "one literal; $HOME".into()],
            })
    }

    #[test]
    fn codedb_vibe_unsupported_or_unencodable_is_off() {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};
        assert!(!supported("3.2.1"));
        for server in [
            WorkerServer {
                command: "relative".into(),
                args: vec![],
            },
            WorkerServer {
                command: OsString::from_vec(vec![b'/', 0xff]).into(),
                args: vec![],
            },
            WorkerServer {
                command: "/absolute".into(),
                args: vec![OsString::from_vec(vec![0xff])],
            },
        ] {
            assert!(registration(server).is_none());
        }
    }
}
