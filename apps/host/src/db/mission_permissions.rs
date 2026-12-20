use rusqlite::{Connection, OptionalExtension};

pub(crate) fn initial_mode(db: &Connection, mission: &str) -> rusqlite::Result<Option<String>> {
    // Standalone service fixtures can open only the schema for that service.
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='mission_permission_modes' AND type='table')",
        [],
        |row| row.get(0),
    )?;
    if !exists {
        return Ok(None);
    }
    db.query_row(
        "SELECT mode FROM mission_permission_modes WHERE mission_id=?",
        [mission],
        |row| row.get(0),
    )
    .optional()
}
