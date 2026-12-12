use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use sakti_protocol::{
    PlanProject, PlanSnapshot, PlanTurn, PlanTurnErrorCode, PlanTurnStatus, Project,
    ProjectSnapshot, SubmitPlanTurn,
};
use serde::de::DeserializeOwned;
use uuid::Uuid;

use crate::projects::Registration;

const COLUMNS: &str = "request_id, status, user_text, assistant_text, error_code, error_project_id";
const CONTEXT_BYTES: usize = 64 * 1024;

// Version zero is the 2a1803e schema. Its CHECK constraint does not admit
// project_unavailable, so add the new fields AND replace that constraint atomically.
const SCHEMA: &str = "
CREATE TABLE projects (
    project_id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    root_path TEXT NOT NULL,
    common_dir TEXT UNIQUE NOT NULL
);
CREATE TABLE plan_turns (
    sequence INTEGER PRIMARY KEY,
    request_id TEXT NOT NULL UNIQUE,
    status TEXT NOT NULL,
    user_text TEXT NOT NULL,
    assistant_text TEXT NOT NULL DEFAULT '',
    error_code TEXT,
    error_project_id TEXT REFERENCES projects(project_id),
    CHECK (
      (status IN ('running','completed') AND error_code IS NULL AND error_project_id IS NULL)
      OR (status = 'interrupted' AND error_code IS NOT NULL
          AND error_code = 'host_interrupted' AND error_project_id IS NULL)
      OR (status = 'failed' AND error_code IS NOT NULL AND (
           (error_code = 'project_unavailable' AND error_project_id IS NOT NULL)
           OR (error_project_id IS NULL AND error_code IN (
               'harness_unavailable','harness_auth_required','harness_failed',
               'harness_timeout','reply_too_large'))))
    )
);
CREATE TABLE plan_turn_projects (
    request_id TEXT NOT NULL REFERENCES plan_turns(request_id),
    project_id TEXT NOT NULL REFERENCES projects(project_id),
    name TEXT NOT NULL,
    commit_id TEXT,
    PRIMARY KEY(request_id, project_id)
);
";

#[derive(Clone)]
pub(super) struct Store(PathBuf);

pub(super) enum Acceptance {
    New(PlanTurn),
    Replay(PlanTurn),
    IdConflict,
    InvalidScope,
    UnknownProject,
    Busy,
}

impl Store {
    pub(super) fn initialize(path: PathBuf) -> rusqlite::Result<Self> {
        let mut connection = Connection::open(&path)?;
        connection.pragma_update(None, "foreign_keys", true)?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match version {
            0 => {
                let upgrade = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='plan_turns')",
                    [], |row| row.get::<_, bool>(0),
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
            }
            1 => {}
            _ => return Err(rusqlite::Error::InvalidQuery),
        }
        tx.execute(
            "UPDATE plan_turns SET status='interrupted', error_code='host_interrupted'
             WHERE status='running'",
            [],
        )?;
        tx.commit()?;
        Ok(Self(path))
    }

    pub(super) async fn projects(&self) -> rusqlite::Result<ProjectSnapshot> {
        self.run(|conn| {
            let mut stmt =
                conn.prepare("SELECT project_id, name, root_path FROM projects ORDER BY rowid")?;
            let projects = stmt
                .query_map([], decode_project)?
                .collect::<Result<_, _>>()?;
            Ok(ProjectSnapshot { projects })
        })
        .await
    }

    pub(super) async fn register(&self, entry: Registration) -> rusqlite::Result<(bool, Project)> {
        self.run(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if let Some(project) = tx
                .query_row(
                    "SELECT project_id, name, root_path FROM projects WHERE common_dir=?1",
                    [&entry.common],
                    decode_project,
                )
                .optional()?
            {
                return Ok((false, project));
            }
            let project = Project {
                project_id: Uuid::new_v4().to_string(),
                name: entry.name,
                root_path: entry.root,
            };
            tx.execute(
                "INSERT INTO projects(project_id,name,root_path,common_dir) VALUES (?1,?2,?3,?4)",
                params![
                    project.project_id,
                    project.name,
                    project.root_path,
                    entry.common
                ],
            )?;
            tx.commit()?;
            Ok((true, project))
        })
        .await
    }

    pub(super) async fn snapshot(&self) -> rusqlite::Result<PlanSnapshot> {
        self.run(|connection| {
            let tx = connection.transaction()?;
            let mut query = tx.prepare(&format!(
                "SELECT {COLUMNS} FROM plan_turns ORDER BY sequence"
            ))?;
            let turns = query
                .query_map([], |row| decode_turn(&tx, row))?
                .collect::<Result<_, _>>()?;
            Ok(PlanSnapshot { turns })
        })
        .await
    }

    pub(super) async fn accept(&self, submission: SubmitPlanTurn) -> rusqlite::Result<Acceptance> {
        let scope = canonical_scope(&submission.project_ids);
        self.run(move |connection| {
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let existing = tx
                .query_row(
                    &format!("SELECT {COLUMNS} FROM plan_turns WHERE request_id=?1"),
                    [&submission.request_id],
                    |row| decode_turn(&tx, row),
                )
                .optional()?;
            if let Some(turn) = existing {
                let matches = scope.as_ref().is_some_and(|ids| {
                    turn.project_scope
                        .iter()
                        .map(|p| &p.project_id)
                        .eq(ids.iter())
                });
                return Ok(if turn.user_text == submission.text && matches {
                    Acceptance::Replay(turn)
                } else {
                    Acceptance::IdConflict
                });
            }
            let Some(ids) = scope else {
                return Ok(Acceptance::InvalidScope);
            };
            let mut project_scope = Vec::with_capacity(ids.len());
            for id in ids {
                let name = tx
                    .query_row(
                        "SELECT name FROM projects WHERE project_id=?1",
                        [&id],
                        |row| row.get(0),
                    )
                    .optional()?;
                let Some(name) = name else {
                    return Ok(Acceptance::UnknownProject);
                };
                project_scope.push(PlanProject {
                    project_id: id,
                    name,
                    commit: None,
                });
            }
            let running: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM plan_turns WHERE status='running')",
                [],
                |row| row.get(0),
            )?;
            if running {
                return Ok(Acceptance::Busy);
            }
            tx.execute(
                "INSERT INTO plan_turns(request_id,status,user_text) VALUES (?1,'running',?2)",
                params![submission.request_id, submission.text],
            )?;
            for project in &project_scope {
                tx.execute(
                    "INSERT INTO plan_turn_projects(request_id,project_id,name) VALUES (?1,?2,?3)",
                    params![submission.request_id, project.project_id, project.name],
                )?;
            }
            tx.commit()?;
            Ok(Acceptance::New(PlanTurn {
                request_id: submission.request_id,
                status: PlanTurnStatus::Running,
                user_text: submission.text,
                assistant_text: String::new(),
                error_code: None,
                project_scope,
                error_project_id: None,
                exploration_id: None,
            }))
        })
        .await
    }

    pub(super) async fn location(
        &self,
        project_id: String,
    ) -> rusqlite::Result<(PathBuf, PathBuf)> {
        self.run(move |connection| {
            connection.query_row(
                "SELECT root_path, common_dir FROM projects WHERE project_id=?1",
                [project_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?.into(),
                        row.get::<_, String>(1)?.into(),
                    ))
                },
            )
        })
        .await
    }

    pub(super) async fn pin(
        &self,
        id: String,
        project: String,
        commit: String,
    ) -> rusqlite::Result<()> {
        self.run(move |connection| {
            updated(connection.execute(
                "UPDATE plan_turn_projects SET commit_id=?3 WHERE request_id=?1 AND project_id=?2
                 AND commit_id IS NULL AND EXISTS(SELECT 1 FROM plan_turns WHERE request_id=?1 AND status='running')",
                params![id,project,commit],
            )?)
        }).await
    }

    pub(super) async fn append(&self, request_id: &str, chunk: &str) -> rusqlite::Result<()> {
        let (id, chunk) = (request_id.to_owned(), chunk.to_owned());
        self.run(move |connection| {
            updated(connection.execute(
                "UPDATE plan_turns SET assistant_text = assistant_text || ?2
                 WHERE request_id = ?1 AND status = 'running'",
                params![id, chunk],
            )?)
        })
        .await
    }

    pub(super) async fn finish(
        &self,
        request_id: String,
        error: Option<PlanTurnErrorCode>,
        project: Option<String>,
    ) -> rusqlite::Result<()> {
        use PlanTurnErrorCode::*;
        let (status, code) = match error {
            None => ("completed", None),
            Some(HostInterrupted) => ("interrupted", Some("host_interrupted")),
            Some(HarnessUnavailable) => ("failed", Some("harness_unavailable")),
            Some(HarnessAuthRequired) => ("failed", Some("harness_auth_required")),
            Some(HarnessFailed) => ("failed", Some("harness_failed")),
            Some(HarnessTimeout) => ("failed", Some("harness_timeout")),
            Some(ReplyTooLarge) => ("failed", Some("reply_too_large")),
            Some(ProjectUnavailable) => ("failed", Some("project_unavailable")),
        };
        self.run(move |connection| {
            updated(connection.execute(
                "UPDATE plan_turns SET status=?2, error_code=?3, error_project_id=?4
                 WHERE request_id=?1 AND status='running'",
                params![request_id, status, code, project],
            )?)
        })
        .await
    }

    pub(super) async fn context(
        &self,
        current_id: String,
    ) -> rusqlite::Result<Vec<(String, String)>> {
        self.run(move |connection| {
            // An exchange is eligible iff no member of its scope is absent
            // from the current scope. Old rows have no members (empty set).
            let mut query = connection.prepare(
                "SELECT user_text, assistant_text FROM plan_turns t
                 WHERE status='completed' AND NOT EXISTS (
                    SELECT 1 FROM plan_turn_projects old WHERE old.request_id=t.request_id
                    AND NOT EXISTS (SELECT 1 FROM plan_turn_projects current
                        WHERE current.request_id=?1 AND current.project_id=old.project_id))
                 ORDER BY sequence DESC",
            )?;
            let mut rows = query.query([current_id])?;
            let mut remaining = CONTEXT_BYTES;
            let mut pairs = Vec::new();
            while let Some(row) = rows.next()? {
                let user: String = row.get(0)?;
                let assistant: String = row.get(1)?;
                let bytes = user.len() + assistant.len();
                if bytes > remaining {
                    break;
                }
                remaining -= bytes;
                pairs.push((user, assistant));
            }
            pairs.reverse();
            Ok(pairs)
        })
        .await
    }

    async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> rusqlite::Result<T> {
        let path = self.0.clone();
        tokio::task::spawn_blocking(move || operation(&mut open_existing(&path)?))
            .await
            .map_err(|_| rusqlite::Error::ExecuteReturnedResults)?
    }
}

fn canonical_scope(ids: &[String]) -> Option<Vec<String>> {
    let mut scope = ids
        .iter()
        .map(|id| Uuid::parse_str(id).ok().map(|id| id.to_string()))
        .collect::<Option<Vec<_>>>()?;
    scope.sort_unstable();
    scope.dedup();
    (scope.len() <= 8).then_some(scope)
}

fn open_existing(path: &Path) -> rusqlite::Result<Connection> {
    let connection =
        Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    connection.pragma_update(None, "foreign_keys", true)?;
    Ok(connection)
}

fn updated(rows: usize) -> rusqlite::Result<()> {
    if rows == 1 {
        Ok(())
    } else {
        Err(rusqlite::Error::QueryReturnedNoRows)
    }
}

fn decode_enum<T: DeserializeOwned>(column: usize, text: String) -> rusqlite::Result<T> {
    T::deserialize(serde::de::value::StringDeserializer::<
        serde::de::value::Error,
    >::new(text))
    .map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn decode_project(row: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        project_id: row.get(0)?,
        name: row.get(1)?,
        root_path: row.get(2)?,
    })
}

fn decode_turn(conn: &Connection, row: &Row<'_>) -> rusqlite::Result<PlanTurn> {
    let id: String = row.get(0)?;
    let mut scope = conn.prepare_cached(
        "SELECT project_id, name, commit_id FROM plan_turn_projects WHERE request_id=?1 ORDER BY project_id",
    )?;
    let project_scope = scope
        .query_map([&id], |p| {
            Ok(PlanProject {
                project_id: p.get(0)?,
                name: p.get(1)?,
                commit: p.get(2)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(PlanTurn {
        request_id: id,
        status: decode_enum(1, row.get(1)?)?,
        user_text: row.get(2)?,
        assistant_text: row.get(3)?,
        error_code: row
            .get::<_, Option<String>>(4)?
            .map(|text| decode_enum(4, text))
            .transpose()?,
        error_project_id: row.get(5)?,
        project_scope,
        exploration_id: None,
    })
}
