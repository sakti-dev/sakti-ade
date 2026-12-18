use std::{fs, path::Path};

use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};
use sakti_protocol::ManagedSkill;
use uuid::Uuid;

use super::{Error, installer::SkillKey};
use crate::db::{Policy, open};

pub(super) fn list(root: &Path) -> Result<Vec<ManagedSkill>, Error> {
    let db = open(root.join("host.sqlite3"), Policy::ChatRead).map_err(db_error)?;
    let mut stmt = db
        .prepare("SELECT id, source, slug, name, enabled FROM managed_skills ORDER BY source, slug")
        .map_err(db_error)?;
    let result = stmt.query_map([], row).map_err(db_error)?;
    result.collect::<rusqlite::Result<_>>().map_err(db_error)
}

pub(super) fn find(root: &Path, key: &SkillKey) -> Result<Option<ManagedSkill>, Error> {
    let db = open(root.join("host.sqlite3"), Policy::ChatRead).map_err(db_error)?;
    db.query_row(
        "SELECT id, source, slug, name, enabled FROM managed_skills WHERE source=?1 AND slug=?2",
        params![key.source, key.slug],
        row,
    )
    .optional()
    .map_err(db_error)
}

pub(super) fn publish(
    root: &Path,
    key: SkillKey,
    name: String,
    files: &Path,
) -> Result<ManagedSkill, Error> {
    let skill = ManagedSkill {
        id: Uuid::new_v4().to_string(),
        source: key.source,
        slug: key.slug,
        name,
        enabled: false,
    };
    let mut db = open(root.join("host.sqlite3"), Policy::ApprovalOrLifecycle).map_err(db_error)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(db_error)?;
    tx.execute(
        "INSERT INTO managed_skills(id, source, slug, name) VALUES(?1, ?2, ?3, ?4)",
        params![skill.id, skill.source, skill.slug, skill.name],
    )
    .map_err(db_error)?;
    let destination = root.join("skills").join(&skill.id);
    fs::rename(files, &destination).map_err(|_| Error::Unavailable)?;
    if let Err(error) = tx.commit() {
        let _ = fs::remove_dir_all(destination);
        return Err(db_error(error));
    }
    Ok(skill)
}

pub(super) fn set_enabled(root: &Path, id: Uuid, enabled: bool) -> Result<ManagedSkill, Error> {
    let db = open(root.join("host.sqlite3"), Policy::ApprovalOrLifecycle).map_err(db_error)?;
    db.query_row(
        "UPDATE managed_skills SET enabled=?2 WHERE id=?1 RETURNING id, source, slug, name, enabled",
        params![id.to_string(), enabled],
        row,
    )
    .optional()
    .map_err(db_error)?
    .ok_or(Error::NotFound)
}

fn row(row: &Row<'_>) -> rusqlite::Result<ManagedSkill> {
    Ok(ManagedSkill {
        id: row.get(0)?,
        source: row.get(1)?,
        slug: row.get(2)?,
        name: row.get(3)?,
        enabled: row.get(4)?,
    })
}

pub(super) fn db_error(error: rusqlite::Error) -> Error {
    tracing::warn!(event = "managed_skills_store_failed", %error);
    Error::Unavailable
}
