use std::{collections::HashSet, path::PathBuf};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State, rejection::JsonRejection},
    http::StatusCode,
    response::Response,
    routing::{get, put},
};
use rusqlite::Connection;
use sakti_protocol::{LOCAL_SKILLS_PATH, LocalSkill, LocalSkills, SetSkillEnabled};

use super::{Error, blocking, reply, store::db_error};
use crate::db::{Policy, open};
use crate::harnesses::toolkits::skill_inventory;

#[derive(Clone)]
struct Local {
    database: PathBuf,
    roots: Vec<PathBuf>,
}

pub(super) fn router(root: PathBuf) -> Router {
    Router::new()
        .route(LOCAL_SKILLS_PATH, get(list))
        .route("/v1/skills/local/{id}", put(set_enabled))
        .layer(DefaultBodyLimit::max(4096))
        .with_state(Local {
            database: root.join("host.sqlite3"),
            roots: skill_inventory::roots(),
        })
}

async fn list(State(local): State<Local>) -> Result<Response, Error> {
    let skills = blocking(move || local.list()).await?;
    Ok(reply(StatusCode::OK, LocalSkills { skills }))
}

async fn set_enabled(
    State(local): State<Local>,
    Path(id): Path<String>,
    body: Result<Json<SetSkillEnabled>, JsonRejection>,
) -> Result<Response, Error> {
    if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(Error::InvalidRequest);
    }
    let Json(request) = body.map_err(|_| Error::InvalidRequest)?;
    let skill = blocking(move || local.set_enabled(&id, request.enabled)).await?;
    Ok(reply(StatusCode::OK, skill))
}

impl Local {
    fn list(&self) -> Result<Vec<LocalSkill>, Error> {
        let mut skills: Vec<_> = skill_inventory::scan(&self.roots)
            .map_err(|_| Error::Unavailable)?
            .into_iter()
            .map(|(skill, _)| skill)
            .collect();
        let db = open(&self.database, Policy::ChatRead).map_err(db_error)?;
        let mut stmt = db
            .prepare("SELECT id FROM local_skill_enablement")
            .map_err(db_error)?;
        let enabled = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(db_error)?
            .collect::<rusqlite::Result<HashSet<_>>>()
            .map_err(db_error)?;
        for skill in &mut skills {
            skill.enabled = enabled.contains(&skill.id);
        }
        Ok(skills)
    }

    fn set_enabled(&self, id: &str, enabled: bool) -> Result<LocalSkill, Error> {
        let mut skill = skill_inventory::scan(&self.roots)
            .map_err(|_| Error::Unavailable)?
            .into_iter()
            .map(|(skill, _)| skill)
            .find(|skill| skill.id == id)
            .ok_or(Error::NotFound)?;
        let db = open(&self.database, Policy::ApprovalOrLifecycle).map_err(db_error)?;
        save_preference(&db, id, enabled)?;
        skill.enabled = enabled;
        Ok(skill)
    }
}

fn save_preference(db: &Connection, id: &str, enabled: bool) -> Result<(), Error> {
    let sql = if enabled {
        "INSERT INTO local_skill_enablement(id) VALUES (?1) ON CONFLICT(id) DO NOTHING"
    } else {
        "DELETE FROM local_skill_enablement WHERE id = ?1"
    };
    db.execute(sql, [id]).map_err(db_error)?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn inventory_uses_existing_skills_and_keeps_preferences_across_aliases() {
        let root = tempfile::tempdir().unwrap();
        let agents = root.path().join(".agents");
        let config = root.path().join("config/agents");
        for path in [
            agents.join("skills/tracked"),
            agents.join("skills/loose"),
            agents.join("skills/empty"),
            config.join("skills/tracked"),
        ] {
            fs::create_dir_all(path).unwrap();
        }
        for path in [
            agents.join("skills/tracked"),
            agents.join("skills/loose"),
            config.join("skills/tracked"),
        ] {
            fs::write(path.join("SKILL.md"), "# Fixture").unwrap();
        }
        let alias = config.join("skills/alias");
        std::os::unix::fs::symlink(agents.join("skills/tracked"), &alias).unwrap();
        let lock = agents.join(".skill-lock.json");
        let original = r#"{"version":3,"skills":{"tracked":{"source":"Example/Skills"},"gone":{"source":"example/skills"},"empty":{"source":"example/skills"}}}"#;
        fs::write(&lock, original).unwrap();
        let database = root.path().join("host.sqlite3");
        Connection::open(&database)
            .unwrap()
            .execute_batch(include_str!(
                "../../sql/migrations/startup-managed-skills.sql"
            ))
            .unwrap();
        let local = Local {
            database: database.clone(),
            roots: vec![agents.clone(), config.clone()],
        };

        let listed = local.list().unwrap();
        assert_eq!(
            listed.len(),
            3,
            "an alias, a missing skill and an empty folder should not add rows"
        );
        assert!(listed.iter().all(|skill| !skill.enabled));
        let tracked = listed
            .iter()
            .find(|skill| skill.source.as_deref() == Some("example/skills"))
            .unwrap();
        assert_eq!(tracked.slug, "tracked");
        assert_eq!(
            listed.iter().filter(|skill| skill.source.is_none()).count(),
            2
        );
        local.set_enabled(&tracked.id, true).unwrap();

        let reopened = Local {
            database,
            roots: vec![config, agents.clone()],
        };
        assert!(
            reopened
                .list()
                .unwrap()
                .iter()
                .any(|skill| skill.id == tracked.id && skill.enabled)
        );
        fs::remove_file(alias).unwrap();
        assert!(
            reopened
                .list()
                .unwrap()
                .iter()
                .any(|skill| skill.id == tracked.id && skill.enabled)
        );
        assert_eq!(fs::read_to_string(lock).unwrap(), original);
        fs::remove_file(agents.join("skills/tracked/SKILL.md")).unwrap();
        assert!(matches!(
            reopened.set_enabled(&tracked.id, false),
            Err(Error::NotFound)
        ));
    }
}
