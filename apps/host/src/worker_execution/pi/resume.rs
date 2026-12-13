//! Only a Host-selected attempt-local file. No provider-supplied path or
//! path derived from a native thread ID. A missing file is NOT a rebuild grant.
use super::WorkerRun;
use serde_json::{Value, json};
use std::{io, os::unix::fs::MetadataExt, path::Path};

pub(crate) fn restore(run: &WorkerRun, dir: &Path) -> Option<Value> {
    if run.selection.configuration.agent_id != "pi"
        || super::directory(run, false).ok()?.as_path() != dir
    {
        return None;
    }
    let file = dir.join("session");
    match file.symlink_metadata() {
        Ok(m)
            if m.is_file()
                && m.nlink() == 1
                && m.mode() & 0o7777 == 0o600
                && m.uid() == unsafe { libc::geteuid() } => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        _ => return None,
    }
    Some(json!({"type":"switch_session","sessionPath":file}))
}

// This does not replace model, bridge, session header/cwd, or grant checks.
pub(crate) fn idle(state: &Value, dir: &Path, id: &str) -> bool {
    state["sessionId"] == id
        && state["sessionFile"] == json!(dir.join("session"))
        && state["isStreaming"] == false
        && state["isCompacting"] == false
        && state["autoCompactionEnabled"] == false
        && state["pendingMessageCount"] == 0
}
