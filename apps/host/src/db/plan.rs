use rusqlite::{Transaction, params};
use uuid::Uuid;

// Version zero is the 2a1803e schema. Its CHECK constraint does not admit
// project_unavailable, so add the new fields AND replace that constraint atomically.
const SCHEMA: &str = include_str!("../../sql/migrations/001b-plan.sql");

/// Runs under the process lock, in the same transaction as startup recovery.
pub(crate) fn migrate(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    let version: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    match version {
        0 => {
            migrate_v0_to_v1(tx)?;
            migrate_v1_to_v2(tx)
        }
        1 => migrate_v1_to_v2(tx),
        2..=super::CURRENT_VERSION => Ok(()),
        _ => Err(rusqlite::Error::InvalidQuery),
    }?;
    tx.execute_batch(include_str!(
        "../../sql/migrations/startup-plan-answer-selections.sql"
    ))?;
    let has_explicit: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('plan_answer_selections') WHERE name='explicit')",
        [],
        |row| row.get(0),
    )?;
    if !has_explicit {
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-plan-explicit-selection.sql"
        ))?;
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS plan_index_failures(
            request_id TEXT PRIMARY KEY NOT NULL REFERENCES plan_turns(request_id)
        )",
    )?;
    tx.execute_batch(include_str!("../../sql/migrations/startup-plan-native.sql"))?;
    tx.execute(
        "INSERT OR IGNORE INTO captain_identity VALUES (1,?)",
        [Uuid::new_v4().to_string()],
    )?;
    tx.prepare("SELECT logical_id,attempt_id,prior_proof,proof,registry_revision,inputs_revision,position,prior_state,delivery,checkpoint_revision,handoffs,project_ids FROM captain_attempts")?;
    tx.prepare("SELECT request_id,position,state FROM captain_session_position")?;
    Ok(())
}

fn migrate_v0_to_v1(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    let upgrade = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='plan_turns')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if upgrade {
        tx.execute_batch(include_str!("../../sql/migrations/001a-rename-legacy.sql"))?;
    }
    tx.execute_batch(SCHEMA)?;
    if upgrade {
        tx.execute_batch(include_str!("../../sql/migrations/001c-copy-legacy.sql"))?;
    }
    tx.execute_batch(include_str!("../../sql/migrations/001d-index.sql"))?;
    Ok(())
}

fn migrate_v1_to_v2(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(include_str!("../../sql/migrations/002a-explorations.sql"))?;
    {
        let mut scoped = tx.prepare(include_str!("../../sql/migrations/002b-scoped.sql"))?;
        let mut rows = scoped.query([])?;
        while let Some(row) = rows.next()? {
            let request_id: String = row.get(0)?;
            let id = Uuid::new_v4().to_string();
            tx.execute(
                include_str!("../../sql/migrations/002c-backfill.sql"),
                params![id, request_id],
            )?;
            tx.execute(
                include_str!("../../sql/migrations/002d-members.sql"),
                params![id, request_id],
            )?;
        }
    }
    tx.execute_batch(include_str!("../../sql/migrations/002e-drop-scope.sql"))
}

/// Shared wire target, re-exported as onboarding::recovery::Target in the Host.
/// Kept here so isolated role/service crates do not need a second HTTP router.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecoveryTarget {
    pub scope: String,
    pub mission_id: String,
    pub attempt_id: String,
}
