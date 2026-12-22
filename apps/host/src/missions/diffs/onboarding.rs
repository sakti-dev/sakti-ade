//! Read the saved onboarding draft with the same pin for Files and Git.

use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Instant,
};

use rusqlite::{Connection, OptionalExtension};
use sakti_mission_diff::{DiffError, Limits, WorktreeIdentity};
use serde_json::{Value, json};

use super::{Error, Key, LIMITS, Result, Service, same_common, wire};

#[derive(PartialEq, Eq)]
pub(super) struct Draft {
    pub(super) identity: WorktreeIdentity,
    common_id: (u64, u64),
}

impl Draft {
    pub(super) fn recheck(&self, db: &Connection, data: &Path, key: &Key) -> Result<()> {
        match worktree(db, data, key) {
            Ok(Some(after)) if &after == self => Ok(()),
            Err(Error::StoreUnavailable) => Err(Error::StoreUnavailable),
            _ => Err(Error::ChangedDuringRead),
        }
    }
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

pub(super) fn git_snapshot(
    db: &Connection,
    service: &Service,
    mission: &str,
    deadline: Instant,
) -> Result<Option<Value>> {
    let project: Option<(String, String)> = db
        .query_row(
            "SELECT m.project_id, p.name FROM onboarding_missions m
             JOIN projects p USING(project_id) WHERE m.mission_id=?",
            [mission],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((project, name)) = project else {
        return Ok(None);
    };
    let key = Key {
        mission: mission.into(),
        project,
    };
    let (status, changes) = match worktree(db, &service.data, &key) {
        Ok(Some(draft)) => {
            let timeout = deadline.saturating_duration_since(Instant::now());
            if timeout.is_zero() {
                return Err(Error::DiffTimeout);
            }
            if !same_common(&draft.identity, draft.common_id) {
                return Err(Error::ChangedDuringRead);
            }
            let result = (service.reader)(&draft.identity, Limits { timeout, ..LIMITS });
            draft.recheck(db, &service.data, &key)?;
            match result {
                Ok(diff) => ("ready", Some(wire::snapshot(diff))),
                Err(DiffError::ChangedDuringRead) => return Err(Error::ChangedDuringRead),
                Err(_) => ("unavailable", None),
            }
        }
        Err(Error::WorktreeNotReady) => ("not_ready", None),
        Err(Error::WorktreeUnavailable) => ("unavailable", None),
        Ok(None) | Err(Error::ProjectNotInMission) => return Err(Error::ChangedDuringRead),
        Err(error) => return Err(error),
    };
    Ok(Some(json!({
        "mission_id": mission,
        "workflow": "onboarding",
        "projects": [{
            "project_id": key.project,
            "name": name,
            "status": status,
            "changes": changes,
            "workers": [],
        }],
        "incomplete": false,
    })))
}
