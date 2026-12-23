//! No SQLite transaction spans filesystem or Git operations.
use crate::db;
use std::path::Path;

use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_mission_diff::DiffError;
use uuid::Uuid;

use super::{DiffServiceError as Error, Key, PendingWake, Result, queries};

impl From<sqlx::Error> for Error {
    fn from(_: sqlx::Error) -> Self {
        Self::StoreUnavailable
    }
}

pub(super) async fn connect(data: &Path) -> Result<SqliteConnection> {
    Ok(db::connect_sqlite(&data.join("host.sqlite3"), db::Policy::Delivery).await?)
}

// Compare the exact strings, including the *whole* serialized Location and
// worktree identity. Never refresh a pin, inode or path from the filesystem.
#[derive(PartialEq, Eq)]
pub(super) struct Record {
    build: String,
    revision: u32,
    base_branch: String,
    pub(super) base: String,
    pub(super) branch: String,
    pub(super) location: String,
    pub(super) directory: String,
    pub(super) path: String,
}

pub(super) struct Observation {
    pub(super) record: Record,
    // A generation guard: an older success must not close a newer outage,
    // nor can a delayed failure recreate a since-recovered incident.
    latest: Option<(i64, bool)>,
}

pub(super) async fn observe(db: &mut SqliteConnection, key: &Key) -> Result<Observation> {
    observe_member(db, key, true).await
}

pub(super) async fn observe_member(
    db: &mut SqliteConnection,
    key: &Key,
    require_ready_build: bool,
) -> Result<Observation> {
    // LEFT JOINs distinguish absence from an unready member, in one snapshot.
    // Membership is the approved Build's, not today's global Project registry.
    let row = queries::observe_member::Query {
        mission_id: &key.mission,
        project_id: &key.project,
    }
    .run(db)
    .await?
    .ok_or(Error::MissionNotFound)?;
    let build = row.build_id.ok_or(Error::BuildNotFound)?;
    if row.project_id.is_none() {
        return Err(Error::ProjectNotInMission);
    }
    if (require_ready_build && row.build_state.as_deref() != Some("ready"))
        || row.member_state.as_deref() != Some("ready")
    {
        return Err(Error::WorktreeNotReady);
    }
    let (
        Some(revision),
        Some(base_branch),
        Some(base),
        Some(branch),
        Some(location),
        Some(directory),
        Some(path),
    ) = (
        row.revision,
        row.base_branch,
        row.base_commit,
        row.branch,
        row.location,
        row.directory_id,
        row.path,
    )
    else {
        return Err(Error::StoreUnavailable);
    };
    let record = Record {
        build,
        revision: u32::try_from(revision).map_err(|_| Error::StoreUnavailable)?,
        base_branch,
        base,
        branch,
        location,
        directory,
        path,
    };
    let latest = row.sequence.zip(row.active.map(|active| active != 0));
    Ok(Observation { record, latest })
}

pub(super) async fn recheck(
    db: &mut SqliteConnection,
    key: &Key,
    before: &Observation,
) -> Result<Observation> {
    match observe(db, key).await {
        Ok(now) if now.record == before.record => Ok(now),
        Err(Error::StoreUnavailable) => Err(Error::StoreUnavailable),
        _ => Err(Error::ChangedDuringRead),
    }
}

pub(super) async fn finish(
    db: &mut SqliteConnection,
    key: &Key,
    before: &Observation,
    failure: Option<DiffError>,
) -> Result<()> {
    let reason = match failure {
        Some(DiffError::WorktreeUnavailable) => Some("worktree_unavailable"),
        Some(DiffError::BaseUnavailable) => Some("base_unavailable"),
        None => None,
        Some(_) => return recheck(db, key, before).await.map(|_| ()),
    };

    // Acquiring the writer slot BEFORE selecting prevents a Build change
    // between the final comparison and either transition, across connections.
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let now = recheck(&mut tx, key, before).await?;
    let active = now.latest.filter(|(_, active)| *active);
    if now.latest != before.latest && !(reason.is_some() && active.is_some()) {
        return Err(Error::ChangedDuringRead);
    }
    match (reason, active) {
        (Some(code), None) => {
            let incident_id = &Uuid::new_v4().to_string();
            queries::insert_incident::Query {
                incident_id,
                mission_id: &key.mission,
                project_id: &key.project,
                build_id: &now.record.build,
                reason: code,
            }
            .run(&mut *tx)
            .await?;
            queries::queue_incident::Query { incident_id }
                .run(&mut *tx)
                .await?;
        }
        (None, Some((sequence, _))) => {
            queries::resolve_incident::Query { sequence }
                .run(&mut *tx)
                .await?;
        }
        _ => {}
    }
    tx.commit().await?;
    Ok(())
}

#[allow(dead_code, reason = "Called by the reserved Leader notification seam")]
pub(super) async fn pending(data: &Path) -> Result<Vec<PendingWake>> {
    let mut db = connect(data).await?;
    Ok(queries::list_pending::Query
        .run(&mut db)
        .await?
        .into_iter()
        .map(|row| PendingWake {
            incident_id: row.incident_id,
            mission_id: row.mission_id,
            project_id: row.project_id,
        })
        .collect())
}
