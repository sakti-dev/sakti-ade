//! Resolve a registered checkout for the read-only worktree readers.
use std::{fs, os::unix::fs::MetadataExt, path::Path, time::Instant};

use reylo::sqlx::SqliteConnection;
use sakti_mission_diff::WorktreeIdentity;

use super::git;

#[rustfmt::skip]
#[allow(dead_code, reason = "Reylo generates additional query methods")]
#[allow(clippy::clone_on_copy, reason = "Reylo 0.13 clones borrowed query parameters")]
#[path = "repository_queries.rs"]
mod queries;

#[derive(Debug)]
pub(crate) enum Error {
    Unknown,
    Unavailable,
}

pub(crate) async fn registered_async(
    db: &mut SqliteConnection,
    project_id: &str,
    deadline: Instant,
) -> Result<(String, WorktreeIdentity), Error> {
    let row = queries::get_registered_checkout::Query { project_id }
        .run(db)
        .await
        .map_err(|_| Error::Unavailable)?
        .ok_or(Error::Unknown)?;
    tokio::task::spawn_blocking(move || {
        verify_checkout(row.root_path, row.common_dir, deadline)
            .map(|identity| (row.name, identity))
    })
    .await
    .map_err(|_| Error::Unavailable)?
}

fn verify_checkout(
    path: String,
    common: String,
    deadline: Instant,
) -> Result<WorktreeIdentity, Error> {
    use Error::Unavailable;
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
    Ok(WorktreeIdentity {
        canonical_root: repo.root,
        canonical_common_dir: repo.common_dir,
        device: stat.dev(),
        inode: stat.ino(),
        expected_ref: branch.to_owned(),
        build_base_commit: repo.commit,
    })
}
