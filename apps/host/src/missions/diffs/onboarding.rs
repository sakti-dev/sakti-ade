//! Resolve a Files request against the saved onboarding draft.

use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use rusqlite::Connection;
use sakti_mission_diff::WorktreeIdentity;

use super::{Error, Key, Result};

#[derive(PartialEq, Eq)]
pub(super) struct Draft {
    pub(super) identity: WorktreeIdentity,
    common_id: (u64, u64),
}

pub(super) fn worktree(db: &Connection, data: &Path, key: &Key) -> Result<Option<Draft>> {
    let mut query = db.prepare(
        "SELECT m.project_id, p.common_dir,
                json_extract(o.document,'$.state') AS state,
                json_extract(o.document,'$.base_commit') AS base_commit,
                json_extract(o.document,'$.worktree_path') AS path,
                json_extract(o.document,'$.worktree_identity[0]') AS device,
                json_extract(o.document,'$.worktree_identity[1]') AS inode
           FROM onboarding_missions m
           LEFT JOIN projects p USING(project_id)
           LEFT JOIN project_onboarding o USING(project_id)
          WHERE m.mission_id=?",
    )?;
    let mut rows = query.query([&key.mission])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    if row.get::<_, String>("project_id")? != key.project {
        return Err(Error::ProjectNotInMission);
    }
    if !matches!(
        row.get::<_, Option<String>>("state")?.as_deref(),
        Some("running" | "discussing" | "ready" | "failed")
    ) {
        return Err(Error::WorktreeNotReady);
    }
    let (Some(path), Some(common), Some(base), Some(device), Some(inode)) = (
        row.get::<_, Option<String>>("path")?,
        row.get::<_, Option<String>>("common_dir")?,
        row.get::<_, Option<String>>("base_commit")?,
        row.get::<_, Option<u64>>("device")?,
        row.get::<_, Option<u64>>("inode")?,
    ) else {
        return Err(Error::WorktreeUnavailable);
    };
    drop(rows);

    let root = data.join("onboarding-worktrees").join(&key.mission);
    let common = PathBuf::from(common);
    if root.as_os_str() != Path::new(&path).as_os_str() || !common.is_absolute() {
        return Err(Error::WorktreeUnavailable);
    }
    let meta = common
        .symlink_metadata()
        .map_err(|_| Error::WorktreeUnavailable)?;
    if !meta.is_dir() {
        return Err(Error::WorktreeUnavailable);
    }
    Ok(Some(Draft {
        identity: WorktreeIdentity {
            canonical_root: root,
            canonical_common_dir: common,
            device,
            inode,
            expected_ref: "HEAD".into(),
            build_base_commit: base,
        },
        common_id: (meta.dev(), meta.ino()),
    }))
}
