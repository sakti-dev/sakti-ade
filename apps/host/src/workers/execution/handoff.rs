use super::WorkerRun;
use crate::lifecycle_contract::SliceDeclaration;
use rusqlite::{Connection, Error, OptionalExtension, Result, params};
use sakti_protocol::SpecificationRevision;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

#[derive(Default, Deserialize, Serialize)]
pub(crate) struct Requirements {
    #[serde(default)]
    pub constraints: Vec<String>,
    #[serde(default)]
    pub acceptance_criteria: Vec<String>,
}

pub(crate) struct Assignment {
    pub slice: SliceDeclaration,
    pub specification: SpecificationRevision,
    pub requirements: Requirements,
}

fn encode(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|_| Error::InvalidQuery)
}

fn decode<T: DeserializeOwned>(value: &str) -> Result<T> {
    serde_json::from_str(value).map_err(|_| Error::InvalidQuery)
}

// Freeze the initial assignment before reserving the first run. An older
// attempt with run history cannot be backfilled from today's slice.
pub(super) fn capture(db: &Connection, run: &WorkerRun) -> Result<()> {
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM worker_runs WHERE attempt_id=?)",
        [&run.attempt.attempt_id],
        |row| row.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    let brief: String = db.query_row(
        "SELECT brief_json FROM mission_approvals WHERE mission_id=?",
        [&run.build.mission_id],
        |row| row.get(0),
    )?;
    let requirements: Requirements = decode(&brief)?;
    db.execute(
        "INSERT INTO worker_handoffs VALUES(?,?,?,?)",
        params![
            run.attempt.attempt_id,
            encode(&run.slice)?,
            encode(&run.specification)?,
            encode(&requirements)?
        ],
    )?;
    Ok(())
}

pub(crate) fn read(db: &Connection, attempt: &str) -> Result<Option<Assignment>> {
    // Standalone adapter fixtures can exercise a pre-feature database.
    #[cfg(test)]
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='worker_handoffs' AND type='table')",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        return Ok(None);
    }
    db.query_row(
        "SELECT slice_json,specification_json,requirements_json
         FROM worker_handoffs WHERE attempt_id=?",
        [attempt],
        |row| {
            Ok(Assignment {
                slice: decode(&row.get::<_, String>(0)?)?,
                specification: decode(&row.get::<_, String>(1)?)?,
                requirements: decode(&row.get::<_, String>(2)?)?,
            })
        },
    )
    .optional()
}
