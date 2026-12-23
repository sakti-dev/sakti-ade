use super::WorkerRun;
use crate::lifecycle_contract::SliceDeclaration;
use reylo::sqlx::{self, Row as _, SqliteConnection};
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

fn encode_sqlx(value: &impl Serialize) -> sqlx::Result<String> {
    serde_json::to_string(value)
        .map_err(|_| sqlx::Error::Protocol("Invalid worker handoff JSON".into()))
}

fn decode_sqlx<T: DeserializeOwned>(value: &str) -> sqlx::Result<T> {
    serde_json::from_str(value)
        .map_err(|_| sqlx::Error::Protocol("Invalid worker handoff JSON".into()))
}

// Freeze the initial assignment before reserving the first run. An older
// attempt with run history cannot be backfilled from today's slice.
pub(super) async fn capture(db: &mut SqliteConnection, run: &WorkerRun) -> sqlx::Result<()> {
    if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM worker_runs WHERE attempt_id=?)")
        .bind(&run.attempt.attempt_id)
        .fetch_one(&mut *db)
        .await?
    {
        return Ok(());
    }
    let brief: String =
        sqlx::query_scalar("SELECT brief_json FROM mission_approvals WHERE mission_id=?")
            .bind(&run.build.mission_id)
            .fetch_one(&mut *db)
            .await?;
    let requirements: Requirements = decode_sqlx(&brief)?;
    sqlx::query("INSERT INTO worker_handoffs VALUES(?,?,?,?)")
        .bind(&run.attempt.attempt_id)
        .bind(encode_sqlx(&run.slice)?)
        .bind(encode_sqlx(&run.specification)?)
        .bind(encode_sqlx(&requirements)?)
        .execute(db)
        .await?;
    Ok(())
}

pub(crate) async fn read_sqlx(
    db: &mut SqliteConnection,
    attempt: &str,
) -> sqlx::Result<Option<Assignment>> {
    // Standalone adapter fixtures can exercise a pre-feature database.
    #[cfg(test)]
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='worker_handoffs' AND type='table')",
    )
    .fetch_one(&mut *db)
    .await?
    {
        return Ok(None);
    }
    let row = sqlx::query(
        "SELECT slice_json,specification_json,requirements_json
         FROM worker_handoffs WHERE attempt_id=?",
    )
    .bind(attempt)
    .fetch_optional(db)
    .await?;
    row.map(|row| {
        Ok(Assignment {
            slice: decode_sqlx(&row.try_get::<String, _>(0)?)?,
            specification: decode_sqlx(&row.try_get::<String, _>(1)?)?,
            requirements: decode_sqlx(&row.try_get::<String, _>(2)?)?,
        })
    })
    .transpose()
}
