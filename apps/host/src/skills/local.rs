use std::{collections::HashSet, path::PathBuf};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State, rejection::JsonRejection},
    http::StatusCode,
    response::Response,
    routing::{get, put},
};
use sakti_protocol::{LOCAL_SKILLS_PATH, LocalSkill, LocalSkills, SetSkillEnabled};

use super::{Error, blocking, reply, store::db_error};
use crate::harnesses::toolkits::skill_inventory;
use crate::{
    db::{Policy, connect_sqlite},
    projects::skill_access::queries,
};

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
    let skills = local.list().await?;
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
    let skill = local.set_enabled(&id, request.enabled).await?;
    Ok(reply(StatusCode::OK, skill))
}

impl Local {
    async fn inventory(&self) -> Result<Vec<LocalSkill>, Error> {
        let roots = self.roots.clone();
        blocking(move || {
            Ok(skill_inventory::scan(&roots)
                .map_err(|_| Error::Unavailable)?
                .into_iter()
                .map(|(skill, _)| skill)
                .collect())
        })
        .await
    }

    async fn list(&self) -> Result<Vec<LocalSkill>, Error> {
        let mut skills = self.inventory().await?;
        let mut db = connect_sqlite(&self.database, Policy::ChatRead)
            .await
            .map_err(db_error)?;
        let enabled: HashSet<_> = queries::list_local_skill_enablement::Query
            .run(&mut db)
            .await
            .map_err(db_error)?
            .into_iter()
            .map(|row| row.id)
            .collect();
        for skill in &mut skills {
            skill.enabled = enabled.contains(&skill.id);
        }
        Ok(skills)
    }

    async fn set_enabled(&self, id: &str, enabled: bool) -> Result<LocalSkill, Error> {
        let mut skill = self
            .inventory()
            .await?
            .into_iter()
            .find(|skill| skill.id == id)
            .ok_or(Error::NotFound)?;
        let mut db = connect_sqlite(&self.database, Policy::ApprovalOrLifecycle)
            .await
            .map_err(db_error)?;
        if enabled {
            queries::enable_local_skill::Query { id }.run(&mut db).await
        } else {
            queries::disable_local_skill::Query { id }
                .run(&mut db)
                .await
        }
        .map_err(db_error)?;
        skill.enabled = enabled;
        Ok(skill)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;

    #[tokio::test]
    async fn inventory_uses_existing_skills_and_keeps_preferences_across_aliases() {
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
        let mut db = connect_sqlite(&database, Policy::ServiceStartup)
            .await
            .unwrap();
        reylo::sqlx::raw_sql(include_str!(
            "../../tests/fixtures/schema/managed-skills.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        drop(db);
        let local = Local {
            database: database.clone(),
            roots: vec![agents.clone(), config.clone()],
        };

        let listed = local.list().await.unwrap();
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
        local.set_enabled(&tracked.id, true).await.unwrap();

        let reopened = Local {
            database,
            roots: vec![config, agents.clone()],
        };
        assert!(
            reopened
                .list()
                .await
                .unwrap()
                .iter()
                .any(|skill| skill.id == tracked.id && skill.enabled)
        );
        fs::remove_file(alias).unwrap();
        assert!(
            reopened
                .list()
                .await
                .unwrap()
                .iter()
                .any(|skill| skill.id == tracked.id && skill.enabled)
        );
        assert!(
            !reopened
                .set_enabled(&tracked.id, false)
                .await
                .unwrap()
                .enabled
        );
        assert!(
            reopened
                .list()
                .await
                .unwrap()
                .iter()
                .all(|skill| !skill.enabled)
        );
        assert_eq!(fs::read_to_string(lock).unwrap(), original);
        fs::remove_file(agents.join("skills/tracked/SKILL.md")).unwrap();
        assert!(matches!(
            reopened.set_enabled(&tracked.id, false).await,
            Err(Error::NotFound)
        ));
    }
}
