use rusqlite::{Transaction, params};
use uuid::Uuid;

// Version zero is the 2a1803e schema. Its CHECK constraint does not admit
// project_unavailable, so add the new fields AND replace that constraint atomically.
const SCHEMA: &str = include_str!("schema-v1.sql");

/// Runs under the process lock, in the same transaction as startup recovery.
pub(super) fn migrate(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    let version: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    match version {
        0 => {
            migrate_v0_to_v1(tx)?;
            migrate_v1_to_v2(tx)
        }
        1 => migrate_v1_to_v2(tx),
        2..=14 => Ok(()),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}

fn migrate_v0_to_v1(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    let upgrade = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='plan_turns')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if upgrade {
        tx.execute_batch("ALTER TABLE plan_turns RENAME TO old_plan_turns;")?;
    }
    tx.execute_batch(SCHEMA)?;
    if upgrade {
        tx.execute_batch(
            "INSERT INTO plan_turns(sequence,request_id,status,user_text,assistant_text,error_code)
             SELECT sequence,request_id,status,user_text,assistant_text,error_code FROM old_plan_turns;
             DROP TABLE old_plan_turns;",
        )?;
    }
    tx.execute_batch(
        "CREATE UNIQUE INDEX only_one_running ON plan_turns(status) WHERE status='running';
         PRAGMA user_version=1;",
    )?;
    Ok(())
}

fn migrate_v1_to_v2(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(include_str!("explorations.sql"))?;
    {
        let mut scoped = tx.prepare(
            "SELECT request_id FROM plan_turns t
             WHERE EXISTS(SELECT 1 FROM plan_turn_projects p WHERE p.request_id=t.request_id)
             ORDER BY sequence",
        )?;
        let mut rows = scoped.query([])?;
        while let Some(row) = rows.next()? {
            let request_id: String = row.get(0)?;
            let id = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO explorations(exploration_id, request_id, status, findings_text, error_code, error_project_id)
                 SELECT ?1, request_id, status, assistant_text, error_code, error_project_id
                 FROM plan_turns WHERE request_id=?2",
                params![id, request_id],
            )?;
            tx.execute(
                "INSERT INTO exploration_projects(exploration_id, project_id, name, commit_id)
                 SELECT ?1, project_id, name, commit_id FROM plan_turn_projects WHERE request_id=?2",
                params![id, request_id],
            )?;
        }
    }
    tx.execute_batch("DROP TABLE plan_turn_projects; PRAGMA user_version=2;")
}
