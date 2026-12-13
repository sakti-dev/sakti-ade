//! No SQLite transaction spans filesystem or Git operations.
use std::{path::Path, time::Duration};

use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use sakti_mission_diff::DiffError;
use uuid::Uuid;

use super::{DiffServiceError as Error, Key, PendingWake, Result};

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::StoreUnavailable
    }
}

pub(super) fn connect(data: &Path) -> Result<Connection> {
    let db =
        Connection::open_with_flags(data.join("host.sqlite3"), OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.busy_timeout(Duration::from_secs(3))?;
    db.pragma_update(None, "foreign_keys", true)?;
    Ok(db)
}

// Compare the exact strings, including the *whole* serialized Location and
// projection identity. Never refresh a pin, inode or path from the filesystem.
#[derive(PartialEq, Eq)]
pub(super) struct Record {
    build: String,
    revision: u32,
    base_branch: String,
    pub(super) base: String,
    pub(super) branch: String,
    pub(super) location: String,
    pub(super) directory: String,
    projection: String,
    pub(super) path: String,
}

pub(super) struct Observation {
    pub(super) record: Record,
    // A generation guard: an older success must not close a newer outage,
    // nor can a delayed failure recreate a since-recovered incident.
    latest: Option<(i64, bool)>,
}

pub(super) fn observe(db: &Connection, key: &Key) -> Result<Observation> {
    // LEFT JOINs distinguish absence from an unready member, in one snapshot.
    // Membership is the approved Build's, not today's global Project registry.
    let mut query = db.prepare(
        "SELECT b.build_id,b.revision,b.state AS build_state,m.project_id,
                m.state AS member_state,m.base_branch,m.base_commit,m.branch,
                m.location,m.directory_id,m.projection_id,m.path,i.sequence,i.active
           FROM mission_approvals a
           LEFT JOIN mission_delivery_gate g ON g.mission_id=a.mission_id
           LEFT JOIN build_authorizations b
             ON b.mission_id=a.mission_id AND b.build_id=g.build_id
           LEFT JOIN build_members m ON m.build_id=b.build_id AND m.project_id=?2
           LEFT JOIN mission_diff_incidents i ON i.sequence=(
               SELECT sequence FROM mission_diff_incidents
                WHERE mission_id=?1 AND project_id=?2 ORDER BY sequence DESC LIMIT 1
           )
          WHERE a.mission_id=?1",
    )?;
    let mut rows = query.query(params![key.mission, key.project])?;
    let row = rows.next()?.ok_or(Error::MissionNotFound)?;
    let build = row
        .get::<_, Option<String>>("build_id")?
        .ok_or(Error::BuildNotFound)?;
    if row.get::<_, Option<String>>("project_id")?.is_none() {
        return Err(Error::ProjectNotInMission);
    }
    if row.get::<_, String>("build_state")? != "ready"
        || row.get::<_, String>("member_state")? != "ready"
    {
        return Err(Error::WorktreeNotReady);
    }
    let record = Record {
        build,
        revision: row.get("revision")?,
        base_branch: row.get("base_branch")?,
        base: row.get("base_commit")?,
        branch: row.get("branch")?,
        location: row.get("location")?,
        directory: row.get("directory_id")?,
        projection: row.get("projection_id")?,
        path: row.get("path")?,
    };
    let latest = row
        .get::<_, Option<i64>>("sequence")?
        .zip(row.get::<_, Option<bool>>("active")?);
    Ok(Observation { record, latest })
}

pub(super) fn recheck(db: &Connection, key: &Key, before: &Observation) -> Result<Observation> {
    match observe(db, key) {
        Ok(now) if now.record == before.record => Ok(now),
        Err(Error::StoreUnavailable) => Err(Error::StoreUnavailable),
        _ => Err(Error::ChangedDuringRead),
    }
}

pub(super) fn finish(
    db: &mut Connection,
    key: &Key,
    before: &Observation,
    failure: Option<DiffError>,
) -> Result<()> {
    let reason = match failure {
        Some(DiffError::WorktreeUnavailable) => Some("worktree_unavailable"),
        Some(DiffError::BaseUnavailable) => Some("base_unavailable"),
        None => None,
        Some(_) => return recheck(db, key, before).map(|_| ()),
    };

    // Acquiring the writer slot BEFORE selecting prevents a Build change
    // between the final comparison and either transition, across connections.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let now = recheck(&tx, key, before)?;
    let active = now.latest.filter(|(_, active)| *active);
    if now.latest != before.latest && !(reason.is_some() && active.is_some()) {
        return Err(Error::ChangedDuringRead);
    }
    match (reason, active) {
        (Some(code), None) => {
            let incident = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO mission_diff_incidents
                 (incident_id,mission_id,project_id,build_id,reason) VALUES(?,?,?,?,?)",
                params![incident, key.mission, key.project, now.record.build, code],
            )?;
            tx.execute(
                "INSERT INTO mission_diff_pending_wakes(incident_id) VALUES(?)",
                [&incident],
            )?;
        }
        (None, Some((sequence, _))) => {
            tx.execute(
                "UPDATE mission_diff_incidents SET active=0 WHERE sequence=? AND active=1",
                [sequence],
            )?;
        }
        _ => {}
    }
    tx.commit()?;
    Ok(())
}

#[allow(dead_code, reason = "Called by the reserved Leader notification seam")]
pub(super) fn pending(data: &Path) -> Result<Vec<PendingWake>> {
    let db = connect(data)?;
    let mut stmt = db.prepare(
        "SELECT i.incident_id,i.mission_id,i.project_id
           FROM mission_diff_pending_wakes w
           JOIN mission_diff_incidents i USING(incident_id)
          ORDER BY w.sequence LIMIT 100",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(PendingWake {
            incident_id: row.get(0)?,
            mission_id: row.get(1)?,
            project_id: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
