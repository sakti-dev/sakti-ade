use std::path::Path;

use reylo::sqlx::{self, Connection as _};
use sakti_protocol::ManagedSkill;
use uuid::Uuid;

use super::{Error, installer::SkillKey};
use crate::{
    db::{Policy, connect_sqlite},
    projects::skill_access::queries,
};

pub(super) async fn list(root: &Path) -> Result<Vec<ManagedSkill>, Error> {
    let mut db = connect_sqlite(&root.join("host.sqlite3"), Policy::ChatRead)
        .await
        .map_err(db_error)?;
    let skills = queries::list_managed_skills::Query
        .run(&mut db)
        .await
        .map_err(db_error)?;
    Ok(skills
        .into_iter()
        .map(|row| ManagedSkill {
            id: row.id,
            source: row.source,
            slug: row.slug,
            name: row.name,
            enabled: row.enabled != 0,
        })
        .collect())
}

pub(super) async fn find(root: &Path, key: &SkillKey) -> Result<Option<ManagedSkill>, Error> {
    let mut db = connect_sqlite(&root.join("host.sqlite3"), Policy::ChatRead)
        .await
        .map_err(db_error)?;
    let skill = queries::find_managed_skill::Query {
        source: &key.source,
        slug: &key.slug,
    }
    .run(&mut db)
    .await
    .map_err(db_error)?;
    Ok(skill.map(|row| ManagedSkill {
        id: row.id,
        source: row.source,
        slug: row.slug,
        name: row.name,
        enabled: row.enabled != 0,
    }))
}

pub(super) async fn publish(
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
    let mut db = connect_sqlite(&root.join("host.sqlite3"), Policy::ApprovalOrLifecycle)
        .await
        .map_err(db_error)?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(db_error)?;
    queries::insert_managed_skill::Query {
        id: &skill.id,
        source: &skill.source,
        slug: &skill.slug,
        name: &skill.name,
    }
    .run(&mut *tx)
    .await
    .map_err(db_error)?;
    let destination = root.join("skills").join(&skill.id);
    tokio::fs::rename(files, &destination)
        .await
        .map_err(|_| Error::Unavailable)?;
    if let Err(error) = tx.commit().await {
        let _ = tokio::fs::remove_dir_all(destination).await;
        return Err(db_error(error));
    }
    Ok(skill)
}

pub(super) async fn set_enabled(
    root: &Path,
    id: Uuid,
    enabled: bool,
) -> Result<ManagedSkill, Error> {
    let mut db = connect_sqlite(&root.join("host.sqlite3"), Policy::ApprovalOrLifecycle)
        .await
        .map_err(db_error)?;
    let row = queries::set_managed_skill_enabled::Query {
        id: &id.to_string(),
        enabled: i64::from(enabled),
    }
    .run(&mut db)
    .await
    .map_err(db_error)?
    .ok_or(Error::NotFound)?;
    Ok(ManagedSkill {
        id: row.id,
        source: row.source,
        slug: row.slug,
        name: row.name,
        enabled: row.enabled != 0,
    })
}

pub(super) fn db_error(error: sqlx::Error) -> Error {
    tracing::warn!(event = "managed_skills_store_failed", %error);
    Error::Unavailable
}
