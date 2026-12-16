use std::{
    path::{Component, Path},
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, params};
use sakti_protocol::ToolKind;

#[derive(Debug)]
pub(crate) enum Event {
    Start {
        ordinal: u32,
        kind: ToolKind,
        path: Option<String>,
    },
    End {
        ordinal: u32,
        failed: bool,
    },
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| u64::try_from(time.as_millis()).ok())
        .unwrap_or(0)
}

fn installed(c: &Connection) -> rusqlite::Result<bool> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='worker_activity_tools')",
        [],
        |row| row.get(0),
    )
}

/// Only emit an ordinary repository-relative path. Tool arguments and raw
/// provider results are never part of this projection.
pub(crate) fn relative_path(value: &str, root: &Path) -> Option<String> {
    let path = Path::new(value);
    let path = if path.is_absolute() {
        path.strip_prefix(root).ok()?
    } else {
        path
    };
    let mut parts = Vec::new();
    for part in path.components() {
        match part {
            Component::CurDir => (),
            Component::Normal(name) => {
                let name = name.to_str()?;
                if name.eq_ignore_ascii_case(".git")
                    || name.chars().any(|c| c.is_control() || c == '\\')
                {
                    return None;
                }
                parts.push(name);
            }
            _ => return None,
        }
    }
    let relative = parts.join("/");
    (!relative.trim().is_empty() && relative.len() <= 256).then_some(relative)
}

#[cfg(test)]
mod tests {
    use super::relative_path;
    use std::path::Path;

    #[test]
    fn paths_reveal_only_bounded_repository_relative_names() {
        let root = Path::new("/work/project");
        assert_eq!(
            relative_path("/work/project/src/main.rs", root).as_deref(),
            Some("src/main.rs")
        );
        for private in [
            "/work/project-other/token",
            "../token",
            ".git/config",
            "x\\token",
            "x\ntoken",
            " ",
        ] {
            assert_eq!(relative_path(private, root), None, "{private:?}");
        }
    }
}

pub(super) fn record(
    c: &Connection,
    operation: &str,
    started: u64,
    event: Event,
) -> rusqlite::Result<()> {
    if !installed(c)? {
        return Ok(());
    }
    match event {
        Event::Start {
            ordinal,
            kind,
            path,
        } => {
            c.execute(
                "INSERT OR IGNORE INTO worker_activity_runs(operation_id,started_ms)
                 SELECT operation_id,?2 FROM worker_runs
                 WHERE operation_id=?1 AND dispatch='dispatched' AND reaped=0",
                params![operation, started],
            )?;
            c.execute(
                "INSERT OR IGNORE INTO worker_activity_tools(operation_id,ordinal,kind,path,status)
                 SELECT a.operation_id,?2,?3,?4,'running'
                 FROM worker_activity_runs a JOIN worker_runs r USING(operation_id)
                 WHERE r.operation_id=?1 AND r.dispatch='dispatched' AND r.reaped=0 AND a.ended_ms IS NULL",
                params![operation, ordinal, kind.as_str(), path],
            )?;
        }
        Event::End { ordinal, failed } => {
            c.execute(
                "UPDATE worker_activity_tools SET status=?3
                 WHERE operation_id=?1 AND ordinal=?2 AND status='running'
                 AND EXISTS(SELECT 1 FROM worker_runs r JOIN worker_activity_runs a USING(operation_id)
                   WHERE r.operation_id=?1 AND r.reaped=0 AND r.dispatch='dispatched' AND a.ended_ms IS NULL)",
                params![operation, ordinal, if failed { "failed" } else { "completed" }],
            )?;
        }
    }
    Ok(())
}

pub(super) fn finish(c: &Connection, operation: &str) -> rusqlite::Result<()> {
    if installed(c)? {
        c.execute(
            "UPDATE worker_activity_runs SET ended_ms=max(started_ms,?2)
             WHERE operation_id=?1 AND ended_ms IS NULL",
            params![operation, now()],
        )?;
    }
    Ok(())
}
