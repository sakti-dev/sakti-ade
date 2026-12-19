//! The display string is not an identity: two different Unix names may
//! contain the same replacement character after lossy UTF-8 conversion.
use std::{fmt::Write, os::unix::ffi::OsStrExt};

use sakti_mission_diff::{ChangeContent, ChangeKind, Changes, FileChange, MissionDiff};
use serde_json::{Value, json};

pub(crate) fn snapshot(diff: MissionDiff) -> Value {
    json!({
        "base_commit": diff.base_commit,
        "head_commit": diff.head_commit,
        "integrated": section(diff.integrated),
        "staged": section(diff.staged),
        "unstaged": section(diff.unstaged),
        "untracked": section(diff.untracked),
    })
}

fn section(changes: Changes) -> Value {
    let entries: Vec<_> = changes.entries.into_iter().map(entry).collect();
    json!({"entries": entries, "incomplete": changes.incomplete})
}

fn entry(change: FileChange) -> Value {
    let path = change.path.as_os_str();
    let mut hex = String::with_capacity(path.len() * 2);
    for byte in path.as_bytes() {
        let _ = write!(hex, "{byte:02x}");
    }
    let kind = match change.kind {
        ChangeKind::Added => "added",
        ChangeKind::Modified => "modified",
        ChangeKind::Deleted => "deleted",
        ChangeKind::TypeChanged => "type_changed",
        ChangeKind::Unmerged => "unmerged",
        ChangeKind::Other => "other",
    };
    let content = match change.content {
        ChangeContent::Text { patch, truncated } => {
            json!({"kind":"text", "patch":patch, "truncated":truncated})
        }
        ChangeContent::Binary => json!({"kind":"binary"}),
        ChangeContent::Unavailable => json!({"kind":"unavailable"}),
    };
    json!({"path":path.to_string_lossy(), "path_hex":hex, "kind":kind, "content":content})
}
