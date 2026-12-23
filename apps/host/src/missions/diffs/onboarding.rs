//! Read the saved onboarding draft with the same pin for Files and Git.

use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Instant,
};

use reylo::sqlx::SqliteConnection;
use sakti_mission_diff::{DiffError, Limits, WorktreeIdentity};
use serde_json::{Value, json};

use super::{Error, Key, LIMITS, Result, Service, queries, same_common, wire};

#[derive(PartialEq, Eq)]
pub(super) struct Draft {
    pub(super) identity: WorktreeIdentity,
    common_id: (u64, u64),
}

impl Draft {
    pub(super) async fn recheck(
        &self,
        db: &mut SqliteConnection,
        data: &Path,
        key: &Key,
    ) -> Result<()> {
        match worktree(db, data, key).await {
            Ok(Some(after)) if &after == self => Ok(()),
            Err(Error::StoreUnavailable) => Err(Error::StoreUnavailable),
            _ => Err(Error::ChangedDuringRead),
        }
    }
}

pub(super) async fn worktree(
    db: &mut SqliteConnection,
    data: &Path,
    key: &Key,
) -> Result<Option<Draft>> {
    let Some(row) = (queries::get_onboarding_draft::Query {
        mission_id: &key.mission,
    })
    .run(db)
    .await?
    else {
        return Ok(None);
    };
    if row.project_id != key.project {
        return Err(Error::ProjectNotInMission);
    }
    if !matches!(
        row.state.as_deref(),
        Some("running" | "discussing" | "ready" | "failed")
    ) {
        return Err(Error::WorktreeNotReady);
    }
    let (Some(path), Some(common), Some(base), Some(device), Some(inode)) = (
        row.path,
        row.common_dir,
        row.base_commit,
        row.device,
        row.inode,
    ) else {
        return Err(Error::WorktreeUnavailable);
    };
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
            device: u64::try_from(device).map_err(|_| Error::StoreUnavailable)?,
            inode: u64::try_from(inode).map_err(|_| Error::StoreUnavailable)?,
            expected_ref: "HEAD".into(),
            build_base_commit: base,
        },
        common_id: (meta.dev(), meta.ino()),
    }))
}

pub(super) async fn git_snapshot(
    db: &mut SqliteConnection,
    service: &Service,
    mission: &str,
    deadline: Instant,
) -> Result<Option<Value>> {
    let Some(row) = (queries::get_onboarding_project::Query {
        mission_id: mission,
    })
    .run(&mut *db)
    .await?
    else {
        return Ok(None);
    };
    let key = Key {
        mission: mission.into(),
        project: row.project_id,
    };
    let (status, changes) = match worktree(db, &service.data, &key).await {
        Ok(Some(draft)) => {
            let timeout = deadline.saturating_duration_since(Instant::now());
            if timeout.is_zero() {
                return Err(Error::DiffTimeout);
            }
            if !same_common(&draft.identity, draft.common_id) {
                return Err(Error::ChangedDuringRead);
            }
            let reader = service.reader.clone();
            let identity = draft.identity.clone();
            let result = tokio::task::spawn_blocking(move || {
                reader(&identity, Limits { timeout, ..LIMITS })
            })
            .await
            .map_err(|_| Error::DiffFailed)?;
            draft.recheck(db, &service.data, &key).await?;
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
            "name": row.name,
            "status": status,
            "changes": changes,
            "workers": [],
        }],
        "incomplete": false,
    })))
}
