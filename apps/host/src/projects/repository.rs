//! Resolve a registered checkout for the read-only worktree readers.
use std::{fs, os::unix::fs::MetadataExt, path::Path, time::Instant};

use rusqlite::{Connection, OptionalExtension};
use sakti_mission_diff::WorktreeIdentity;

use super::git;

#[derive(Debug)]
pub(crate) enum Error {
    Unknown,
    Unavailable,
}

pub(crate) fn registered(
    db: &Connection,
    project: &str,
    deadline: Instant,
) -> Result<(String, WorktreeIdentity), Error> {
    use Error::{Unavailable, Unknown};
    let (name, path, common): (String, String, String) = db
        .query_row(
            "SELECT name, root_path, common_dir FROM projects WHERE project_id=?",
            [project],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|_| Unavailable)?
        .ok_or(Unknown)?;
    let repo = git::checkout(Path::new(&path)).map_err(|_| Unavailable)?;
    if repo.root != Path::new(&path) || repo.common_dir != Path::new(&common) {
        return Err(Unavailable);
    }
    let stat = fs::symlink_metadata(&path).map_err(|_| Unavailable)?;
    if !stat.is_dir() {
        return Err(Unavailable);
    }
    let branch = git::run(
        git::command()
            .map_err(|_| Unavailable)?
            .arg("-C")
            .arg(&path)
            .args(["rev-parse", "--symbolic-full-name", "HEAD"]),
        &[],
        4096,
        false,
        deadline,
    )
    .map_err(|_| Unavailable)?;
    let branch = std::str::from_utf8(&branch)
        .map_err(|_| Unavailable)?
        .strip_suffix('\n')
        .ok_or(Unavailable)?;
    if branch != "HEAD" && !branch.starts_with("refs/heads/") {
        return Err(Unavailable);
    }
    Ok((
        name,
        WorktreeIdentity {
            canonical_root: repo.root,
            canonical_common_dir: repo.common_dir,
            device: stat.dev(),
            inode: stat.ino(),
            expected_ref: branch.to_owned(),
            build_base_commit: repo.commit,
        },
    ))
}
