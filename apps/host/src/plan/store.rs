use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use sakti_protocol::{
    AgentConfiguration, AgentSelection, Exploration, PlanModels, PlanProject, PlanSnapshot,
    PlanTurn, PlanTurnErrorCode, PlanTurnStatus, Project, ProjectSnapshot, ProposalInput,
    SubmitPlanTurn,
};
use serde::de::DeserializeOwned;
use uuid::Uuid;

use super::native::{Checkpoint, NativePlan};
use crate::{agents, catalog, db, projects::Registration};

pub(super) const COLUMNS: &str = "request_id, status, user_text, assistant_text, error_code, error_project_id,
    (SELECT exploration_id FROM explorations WHERE request_id=plan_turns.request_id),
    (SELECT selection_json FROM plan_answer_selections WHERE request_id=plan_turns.request_id AND explicit=1)";
const CONTEXT_BYTES: usize = 64 * 1024;

#[derive(Clone)]
pub(super) struct Store(pub(super) PathBuf);

// Distinguish an adapter without the negotiated transport from a managed
// session that chose not to propose anything (or made only rejected calls).
pub(super) enum Decision {
    Automatic,
    Skip,
    Propose(Box<ProposalInput>),
}

pub(super) enum Acceptance {
    New(PlanTurn),
    Replay(PlanTurn),
    IdConflict,
    InvalidScope,
    UnknownProject,
    AgentSelectionUnavailable,
    Busy,
}

impl Store {
    pub(super) fn initialize(path: PathBuf) -> rusqlite::Result<Self> {
        let mut connection = db::open(&path, db::Policy::PlanStartup)?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        db::plan::migrate(&tx)?;
        tx.prepare("SELECT request_id, checkpoint FROM plan_native_checkpoints")?;
        tx.execute(
            "UPDATE explorations SET status='interrupted', error_code='host_interrupted'
             WHERE status='running'",
            [],
        )?;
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
            let observed = db::activity::installed(&tx)?;
            let mut query = tx.prepare(&format!(
                "SELECT {COLUMNS} FROM plan_turns ORDER BY sequence"
            ))?;
            let turns = query
                .query_map([], |row| decode_turn(&tx, row, observed))?
                .collect::<Result<_, _>>()?;
            Ok(PlanSnapshot {
                turns,
                models: Some(PlanModels {
                    scoped: selected_answer(&tx, false)?.0,
                    unscoped: selected_answer(&tx, true)?.0,
                }),
            })
        })
        .await
    }

    pub(super) async fn exploration(&self, id: String) -> rusqlite::Result<Option<Exploration>> {
        self.run(move |connection| {
            let tx = connection.transaction()?;
            tx.query_row(
                "SELECT exploration_id, request_id, status, findings_text, error_code, error_project_id
                 FROM explorations WHERE exploration_id=?1",
                [&id],
                |row| {
                    Ok(Exploration {
                        exploration_id: row.get(0)?,
                        request_id: row.get(1)?,
                        status: decode_enum(2, row.get(2)?)?,
                        findings_text: row.get(3)?,
                        error_code: decode_error(&tx, row, &row.get::<_, String>(1)?)?,
                        error_project_id: row.get(5)?,
                        project_scope: read_scope(&tx, &id)?,
                    })
                },
            )
            .optional()
        })
        .await
    }

    pub(super) async fn accept(&self, submission: SubmitPlanTurn) -> rusqlite::Result<Acceptance> {
        let root = self
            .0
            .parent()
            .ok_or(rusqlite::Error::InvalidPath(self.0.clone()))?
            .to_owned();
        let scope = canonical_scope(&submission.project_ids);
        self.run(move |connection| {
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let existing = tx
                .query_row(
                    &format!("SELECT {COLUMNS} FROM plan_turns WHERE request_id=?1"),
                    [&submission.request_id],
                    |row| decode_turn(&tx, row, db::activity::installed(&tx)?),
                )
                .optional()?;
            if let Some(turn) = existing {
                let matches = scope.as_ref().is_some_and(|ids| {
                    turn.project_scope
                        .iter()
                        .map(|p| &p.project_id)
                        .eq(ids.iter())
                });
                return Ok(
                    if turn.user_text == submission.text
                        && matches
                        && turn.agent_selection == submission.agent_selection
                    {
                        Acceptance::Replay(turn)
                    } else {
                        Acceptance::IdConflict
                    },
                );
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
            let explicit = submission.agent_selection.is_some();
            let (answer, configured) = if let Some(selection) = &submission.agent_selection {
                if !agents::read_only_selection_available(&tx, &catalog::catalog(&root), selection)?
                {
                    return Ok(Acceptance::AgentSelectionUnavailable);
                }
                (selection.clone(), true)
            } else {
                selected_answer(&tx, project_scope.is_empty())?
            };
            if !explicit && !agents::runtime_enabled(&tx, &answer.configuration.agent_id)? {
                return Ok(Acceptance::AgentSelectionUnavailable);
            }
            tx.execute(
                "INSERT INTO plan_turns(request_id,status,user_text) VALUES (?1,'running',?2)",
                params![submission.request_id, submission.text],
            )?;
            tx.execute(
                "INSERT INTO captain_attempts(logical_id,attempt_id) VALUES(?1,?1)",
                [&submission.request_id],
            )?;
            // Resolve under the same IMMEDIATE transaction as the idempotency
            // check. Replays, restarts and later preference edits cannot reselect.
            let encoded =
                serde_json::to_string(&answer).map_err(|_| rusqlite::Error::InvalidQuery)?;
            tx.execute(
                "INSERT INTO plan_answer_selections(request_id,selection_json,configured,explicit)
                 VALUES(?,?,?,?)",
                params![submission.request_id, encoded, configured, explicit],
            )?;
            let exploration_id = if project_scope.is_empty() {
                None
            } else {
                let id = Uuid::new_v4().to_string();
                tx.execute(
                    "INSERT INTO explorations(exploration_id, request_id, status)
                     VALUES (?1, ?2, 'running')",
                    params![id, submission.request_id],
                )?;
                for project in &project_scope {
                    tx.execute(
                        "INSERT INTO exploration_projects(exploration_id,project_id,name)
                         VALUES (?1,?2,?3)",
                        params![id, project.project_id, project.name],
                    )?;
                }
                Some(id)
            };
            tx.commit()?;
            Ok(Acceptance::New(PlanTurn {
                request_id: submission.request_id,
                runtime_operation_id: None,
                status: PlanTurnStatus::Running,
                user_text: submission.text,
                assistant_text: String::new(),
                activity: None,
                error_code: None,
                project_scope,
                error_project_id: None,
                exploration_id,
                agent_selection: submission.agent_selection,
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
                "UPDATE exploration_projects SET commit_id=?3 WHERE project_id=?2
                 AND (commit_id IS NULL OR (commit_id=?3 AND EXISTS(
                    SELECT 1 FROM captain_attempts WHERE logical_id=?1 AND prior_proof IS NOT NULL)))
                 AND exploration_id=(SELECT exploration_id FROM explorations WHERE request_id=?1 AND status='running')",
                params![id,project,commit],
            )?)
        }).await
    }

    pub(super) async fn append(&self, request_id: &str, chunk: &str) -> rusqlite::Result<()> {
        let (id, chunk) = (request_id.to_owned(), chunk.to_owned());
        self.run(move |connection| {
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            updated(tx.execute(
                "UPDATE plan_turns SET assistant_text = assistant_text || ?2
                 WHERE request_id = ?1 AND status = 'running'",
                params![id, chunk],
            )?)?;
            if let Some(link) = exploration_for_turn(&tx, &id)? {
                updated(tx.execute(
                    "UPDATE explorations SET findings_text=findings_text || ?2
                     WHERE exploration_id=?1 AND status='running'",
                    params![link, chunk],
                )?)?;
            }
            tx.commit()
        })
        .await
    }

    pub(super) async fn finish(
        &self,
        request_id: String,
        error: Option<PlanTurnErrorCode>,
        project: Option<String>,
        decision: Decision,
        native: NativePlan,
        cancellation: (
            tokio::sync::watch::Receiver<bool>,
            tokio::sync::watch::Receiver<bool>,
        ),
    ) -> rusqlite::Result<()> {
        let (stop, shutdown) = cancellation;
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
            // Older Plan tables admit a fixed set of transport error codes.
            Some(IndexUnavailable) => ("failed", Some("harness_unavailable")),
        };
        self.run(move |connection| {
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let exploration = exploration_for_turn(&tx, &request_id)?;
            // A stop can arrive while waiting on SQLite. Check only after
            // acquiring the writer, before publishing either completed row.
            let (status, code) = if error.is_none() && *stop.borrow() {
                ("interrupted", Some("host_interrupted"))
            } else {
                (status, code)
            };
            if project.is_some() && exploration.is_none() {
                return Err(rusqlite::Error::InvalidQuery);
            }
            updated(tx.execute(
                "UPDATE plan_turns SET status=?2, error_code=?3, error_project_id=?4
                 WHERE request_id=?1 AND status='running'",
                params![request_id, status, code, project],
            )?)?;
            if error == Some(IndexUnavailable) {
                tx.execute(
                    "INSERT INTO plan_index_failures(request_id) VALUES (?)",
                    [&request_id],
                )?;
            }
            let operation = super::recovery::physical(&tx, &request_id)?;
            db::activity::finish(&tx, db::activity::Scope::Plan, &operation)?;
            if (!*stop.borrow() && code != Some("host_interrupted")) || *shutdown.borrow() {
                // Only root shutdown is an explicitly recoverable interruption.
                // A provider/user cancel is not a standing human instruction to retry.
                super::recovery::save_witness(&tx, &request_id, status, code, &native)?;
            }
            if let Some(link) = exploration {
                // The composite FK checks that a Project error identifies a saved member.
                updated(tx.execute(
                    "UPDATE explorations SET status=?2, error_code=?3, error_project_id=?4
                     WHERE exploration_id=?1 AND status='running'",
                    params![link, status, code, project],
                )?)?;
            }
            // The preparation pump cannot observe a completed origin without
            // its tool decision. Failed/interrupted exchanges publish nothing.
            if status == "completed" {
                if let Some(checkpoint) = native.completed.get() {
                    let body = serde_json::to_string(checkpoint)
                        .map_err(|_| rusqlite::Error::InvalidQuery)?;
                    tx.execute("DELETE FROM plan_native_checkpoints", [])?;
                    tx.execute(
                        "INSERT INTO plan_native_checkpoints(request_id,checkpoint) VALUES(?,?)",
                        params![request_id, body],
                    )?;
                    super::recovery::advance(&tx, &request_id, &native)?;
                }
                match decision {
                    Decision::Automatic => {}
                    Decision::Propose(input) => {
                        let body = serde_json::to_string(&input)
                            .map_err(|_| rusqlite::Error::InvalidQuery)?;
                        tx.execute(
                            "INSERT INTO toolkit_plan_decisions(request_id,proposal) VALUES(?,?)",
                            params![request_id, body],
                        )?;
                    }
                    Decision::Skip => {
                        tx.execute(
                            "INSERT INTO mission_preparations(request_id,state)
                             VALUES(?,'skipped')",
                            [request_id],
                        )?;
                    }
                }
            }
            tx.commit()
        })
        .await
    }

    pub(super) async fn answer(
        &self,
        request_id: String,
        unscoped: bool,
    ) -> rusqlite::Result<Option<(AgentSelection, Option<Checkpoint>)>> {
        self.run(move |db| {
            let tx = db.transaction()?;
            let raw = tx.query_row(
                "SELECT selection_json FROM plan_answer_selections WHERE request_id=?",
                [&request_id],
                |row| row.get::<_, String>(0),
            )?;
            let selected: AgentSelection = decode_json(&raw)?;
            if let Some(id) = &selected.profile_id {
                let stored = tx
                    .query_row(
                        "SELECT configuration FROM agents_profiles WHERE profile_id=?",
                        [id],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?;
                let profile = stored
                    .as_deref()
                    .map(decode_json::<AgentConfiguration>)
                    .transpose()?;
                if profile.as_ref() != Some(&selected.configuration) {
                    return Ok(None);
                }
            }
            let previous = if unscoped
                && let Some((saved, requested, _)) = last_checkpoint(&tx)?
                && (selected == requested || selected == saved.selection)
            {
                // Vibe records the effective model even when the selected
                // default had model=null. Only that one refinement is legal.
                let mut effective = requested;
                if effective.configuration.model.is_none() {
                    effective.configuration.model = saved.selection.configuration.model.clone();
                }
                if effective != saved.selection {
                    return Ok(None);
                }
                Some(saved)
            } else {
                None
            };
            Ok(Some((selected, previous)))
        })
        .await
    }

    pub(super) async fn context(
        &self,
        current_id: String,
    ) -> rusqlite::Result<Vec<(String, String)>> {
        self.run(move |db| history(db, &current_id)).await
    }

    pub(super) async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> rusqlite::Result<T> {
        let path = self.0.clone();
        tokio::task::spawn_blocking(move || operation(&mut open_existing(&path)?))
            .await
            .map_err(|_| rusqlite::Error::ExecuteReturnedResults)?
    }
}

pub(super) fn decode_json<T: DeserializeOwned>(raw: &str) -> rusqlite::Result<T> {
    serde_json::from_str(raw).map_err(|_| rusqlite::Error::InvalidQuery)
}

// A clean checkpoint must belong to the latest completed global exchange,
// not merely the last turn on some earlier provider with the same name.
fn last_checkpoint(
    db: &Connection,
) -> rusqlite::Result<Option<(Checkpoint, AgentSelection, bool)>> {
    db.query_row(
        "SELECT n.checkpoint,s.selection_json,coalesce(s.configured,0)
         FROM plan_native_checkpoints n LEFT JOIN plan_answer_selections s USING(request_id)
         WHERE n.request_id = (
           SELECT request_id FROM plan_turns
           WHERE status='completed' AND NOT EXISTS (
             SELECT 1 FROM explorations WHERE request_id=plan_turns.request_id)
           ORDER BY sequence DESC LIMIT 1
         )",
        [],
        |row| {
            let saved: Checkpoint = decode_json(&row.get::<_, String>(0)?)?;
            let requested = row
                .get::<_, Option<String>>(1)?
                .as_deref()
                .map(decode_json)
                .transpose()?
                .unwrap_or_else(|| saved.selection.clone());
            Ok((saved, requested, row.get(2)?))
        },
    )
    .optional()
}

fn selected_answer(db: &Connection, unscoped: bool) -> rusqlite::Result<(AgentSelection, bool)> {
    if let Some(selection) = agents::plan_preference(db)? {
        return Ok((selection, true));
    }
    // Keep the old env-var behavior even if the Host was restarted with
    // different environment defaults. Clearing an explicit override, however,
    // must return to the operator default, not inherit the cleared selection.
    if unscoped && let Some((saved, _, false)) = last_checkpoint(db)? {
        return Ok((saved.selection, false));
    }
    Ok((super::vibe::answer_selection(), false))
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
    db::open(path, db::Policy::PlanOrAgents)
}

fn updated(rows: usize) -> rusqlite::Result<()> {
    if rows == 1 {
        Ok(())
    } else {
        Err(rusqlite::Error::QueryReturnedNoRows)
    }
}

pub(super) fn history(
    connection: &Connection,
    current_id: &str,
) -> rusqlite::Result<Vec<(String, String)>> {
    // Historical empty UI scope means "all registered then", not "no Project data".
    // Use the actual mount set captured for each turn, not today's registry as yesterday's.
    let mut query = connection.prepare(
        "WITH visible AS (SELECT project_id FROM projects p WHERE NOT EXISTS(
            SELECT 1 FROM explorations WHERE request_id=?1) OR EXISTS(
            SELECT 1 FROM exploration_projects x JOIN explorations e USING(exploration_id)
            WHERE e.request_id=?1 AND x.project_id=p.project_id))
         SELECT user_text,assistant_text FROM plan_turns t
         LEFT JOIN captain_attempts a ON a.logical_id=t.request_id
         WHERE t.status='completed' AND (
              (a.position IS NOT NULL AND NOT EXISTS(
                 SELECT 1 FROM json_each(a.project_ids) WHERE value NOT IN (SELECT project_id FROM visible)))
           OR (a.position IS NULL AND (
               NOT EXISTS(SELECT 1 FROM explorations WHERE request_id=?1) OR
               (EXISTS(SELECT 1 FROM explorations WHERE request_id=t.request_id) AND NOT EXISTS(
                 SELECT 1 FROM explorations e JOIN exploration_projects x USING(exploration_id)
                 WHERE e.request_id=t.request_id AND x.project_id NOT IN (SELECT project_id FROM visible))))))
         ORDER BY t.sequence DESC",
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

fn exploration_for_turn(conn: &Connection, id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT exploration_id FROM explorations WHERE request_id=?1",
        [id],
        |row| row.get(0),
    )
    .optional()
}

fn read_scope(conn: &Connection, id: &str) -> rusqlite::Result<Vec<PlanProject>> {
    let mut scope = conn.prepare_cached(
        "SELECT project_id, name, commit_id FROM exploration_projects WHERE exploration_id=?1 ORDER BY project_id",
    )?;
    scope
        .query_map([id], |p| {
            Ok(PlanProject {
                project_id: p.get(0)?,
                name: p.get(1)?,
                commit: p.get(2)?,
            })
        })?
        .collect()
}

fn decode_error(
    conn: &Connection,
    row: &Row<'_>,
    request_id: &str,
) -> rusqlite::Result<Option<PlanTurnErrorCode>> {
    let Some(code) = row.get::<_, Option<String>>(4)? else {
        return Ok(None);
    };
    if code == "harness_unavailable"
        && conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM plan_index_failures WHERE request_id=?)",
            [request_id],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Ok(Some(PlanTurnErrorCode::IndexUnavailable));
    }
    decode_enum(4, code).map(Some)
}

pub(super) fn decode_turn(
    conn: &Connection,
    row: &Row<'_>,
    observed: bool,
) -> rusqlite::Result<PlanTurn> {
    let id: String = row.get(0)?;
    let status = decode_enum(1, row.get(1)?)?;
    let physical = if observed {
        super::recovery::physical(conn, &id)?
    } else {
        id.clone()
    };
    let activity = if observed {
        db::activity::read(
            conn,
            db::activity::Scope::Plan,
            &physical,
            status == PlanTurnStatus::Running,
        )?
    } else {
        None
    };
    let exploration_id: Option<String> = row.get(6)?;
    let project_scope = match &exploration_id {
        Some(id) => read_scope(conn, id)?,
        None => Vec::new(),
    };
    Ok(PlanTurn {
        error_code: decode_error(conn, row, &id)?,
        runtime_operation_id: (physical != id).then_some(physical),
        request_id: id,
        status,
        activity,
        user_text: row.get(2)?,
        assistant_text: row.get(3)?,
        error_project_id: row.get(5)?,
        project_scope,
        exploration_id,
        agent_selection: row
            .get::<_, Option<String>>(7)?
            .as_deref()
            .map(decode_json)
            .transpose()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Database(PathBuf);

    impl Database {
        fn create() -> rusqlite::Result<(Self, Store)> {
            let path = std::env::temp_dir().join(format!("sakti-plan-{}.sqlite3", Uuid::new_v4()));
            let store = Store::initialize(path.clone())?;
            Ok((Self(path), store))
        }
    }

    impl Drop for Database {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
            let _ = std::fs::remove_dir_all(self.0.with_extension("runtime"));
        }
    }

    async fn register(store: &Store, name: &str) -> rusqlite::Result<String> {
        let (_, project) = store
            .register(Registration {
                name: name.to_owned(),
                root: format!("/{name}"),
                common: format!("/{name}/.git"),
            })
            .await?;
        Ok(project.project_id)
    }

    #[tokio::test]
    async fn plan_freezes_selection_and_restarts_only_matching_sessions() -> rusqlite::Result<()> {
        let (file, store) = Database::create()?;
        let db = open_existing(&file.0)?;
        db.execute_batch(include_str!("../../sql/migrations/003-agents.sql"))?;
        db.execute_batch(include_str!("../../sql/migrations/startup-agent-roles.sql"))?;
        let profile = Uuid::new_v4().to_string();
        let choice = serde_json::json!({"profile_id":profile,"configuration":{
            "agent_id":"pi","model":"example/one","options":{"thought_level":"high"}
        }});
        db.execute(
            "INSERT INTO agents_profiles(profile_id,name,configuration) VALUES(?,'fixture',?)",
            params![profile, choice["configuration"].to_string()],
        )?;
        db.execute(
            "INSERT INTO agent_role_preferences VALUES('plan',?)",
            [choice.to_string()],
        )?;
        let submit = || SubmitPlanTurn {
            request_id: Uuid::new_v4().to_string(),
            text: "remember".into(),
            project_ids: vec![],
            agent_selection: None,
        };
        let first = submit();
        assert!(matches!(
            store.accept(first.clone()).await?,
            Acceptance::New(_)
        ));
        let other = serde_json::json!({"profile_id":null,"configuration":{
            "agent_id":"mistral-vibe","model":"small","options":{}
        }});
        db.execute(
            "UPDATE agent_role_preferences SET selection_json=?",
            [other.to_string()],
        )?;
        let (accepted, prior) = store.answer(first.request_id.clone(), true).await?.unwrap();
        assert_eq!(serde_json::to_value(&accepted).unwrap(), choice);
        assert!(prior.is_none());
        db.execute(
            "UPDATE agents_profiles SET configuration=?",
            [other["configuration"].to_string()],
        )?;
        assert!(
            store
                .answer(first.request_id.clone(), true)
                .await?
                .is_none()
        );
        db.execute(
            "UPDATE agents_profiles SET configuration=?",
            [choice["configuration"].to_string()],
        )?;
        db.execute(
            "UPDATE plan_turns SET status='completed',assistant_text='ACK' WHERE request_id=?",
            [&first.request_id],
        )?;
        let legacy = serde_json::json!({"selection":choice,"profile":"digest",
            "binding_salt":"salt","session_id":"opaque","history":"legacy"});
        db.execute(
            "INSERT INTO plan_native_checkpoints VALUES(?,?)",
            params![first.request_id, legacy.to_string()],
        )?;
        let store = Store::initialize(file.0.clone())?;
        assert!(matches!(
            store.accept(first.clone()).await?,
            Acceptance::Replay(_)
        ));
        let changed = submit();
        store.accept(changed.clone()).await?;
        let (selected, resume) = store
            .answer(changed.request_id.clone(), true)
            .await?
            .unwrap();
        assert_eq!(serde_json::to_value(selected).unwrap(), other);
        assert!(resume.is_none());
        assert_eq!(
            store.context(changed.request_id).await?,
            [("remember".to_owned(), "ACK".to_owned())]
        );
        // A failed/interrupted attempt cannot advance the clean checkpoint.
        let store = Store::initialize(file.0.clone())?;
        db.execute(
            "UPDATE agent_role_preferences SET selection_json=?",
            [choice.to_string()],
        )?;
        let matching = submit();
        store.accept(matching.clone()).await?;
        let (_, resume) = store.answer(matching.request_id, true).await?.unwrap();
        assert_eq!(resume.unwrap().session_id, "opaque");
        Ok(())
    }

    #[tokio::test]
    async fn index_failure_commits_without_losing_the_accepted_message() -> rusqlite::Result<()> {
        let (_db, store) = Database::create()?;
        let project = register(&store, "member").await?;
        let request = SubmitPlanTurn {
            request_id: Uuid::new_v4().to_string(),
            text: "read project".into(),
            project_ids: vec![project],
            agent_selection: None,
        };
        let Acceptance::New(turn) = store.accept(request.clone()).await? else {
            panic!("scoped turn must be accepted");
        };
        let exploration = turn.exploration_id.expect("scoped exploration");
        store
            .finish(
                request.request_id.clone(),
                Some(PlanTurnErrorCode::IndexUnavailable),
                None,
                Decision::Automatic,
                NativePlan::default(),
                (
                    tokio::sync::watch::channel(false).1,
                    tokio::sync::watch::channel(false).1,
                ),
            )
            .await?;
        let Acceptance::Replay(saved) = store.accept(request).await? else {
            panic!("completed admission failure must replay without dispatch");
        };
        assert_eq!(saved.user_text, "read project");
        assert_eq!(saved.error_code, Some(PlanTurnErrorCode::IndexUnavailable));
        assert_eq!(
            store
                .exploration(exploration)
                .await?
                .expect("exploration")
                .error_code,
            Some(PlanTurnErrorCode::IndexUnavailable),
        );
        Ok(())
    }

    #[tokio::test]
    async fn scoped_updates_roll_back_together_and_replay_never_repins() -> rusqlite::Result<()> {
        let (db, store) = Database::create()?;
        let member = register(&store, "member").await?;
        let outsider = register(&store, "outsider").await?;
        let request = SubmitPlanTurn {
            request_id: Uuid::new_v4().to_string(),
            text: "compare".into(),
            project_ids: vec![member.clone()],
            agent_selection: None,
        };
        let Acceptance::New(turn) = store.accept(request.clone()).await? else {
            panic!("first submission must be accepted")
        };
        let id = turn.exploration_id.expect("scoped turn must be linked");
        let request_id = request.request_id.clone();
        let pin = "a".repeat(40);
        store
            .pin(request_id.clone(), member.clone(), pin.clone())
            .await?;
        assert!(
            store
                .pin(request_id.clone(), member, "b".repeat(40))
                .await
                .is_err()
        );

        // Failure of the second row update must roll back the first row.
        open_existing(&db.0)?.execute_batch(
            "CREATE TRIGGER fail_findings BEFORE UPDATE OF findings_text ON explorations
             BEGIN SELECT RAISE(ABORT, 'simulated write failure'); END;",
        )?;
        assert!(store.append(&request_id, "do not persist").await.is_err());
        open_existing(&db.0)?.execute_batch("DROP TRIGGER fail_findings;")?;
        store.append(&request_id, "retained").await?;
        // The Project exists but is not in this scope: even the turn must remain running.
        assert!(
            store
                .finish(
                    request_id,
                    Some(PlanTurnErrorCode::ProjectUnavailable),
                    Some(outsider),
                    Decision::Automatic,
                    NativePlan::default(),
                    (
                        tokio::sync::watch::channel(false).1,
                        tokio::sync::watch::channel(false).1
                    ),
                )
                .await
                .is_err()
        );
        let before = store.exploration(id.clone()).await?.expect("linked record");
        assert_eq!(before.status, PlanTurnStatus::Running);
        assert_eq!(before.findings_text, "retained");
        let Acceptance::Replay(turn) = store.accept(request.clone()).await? else {
            panic!("running replay must not dispatch")
        };
        assert_eq!(turn.assistant_text, before.findings_text);
        assert_eq!(turn.project_scope, before.project_scope);

        let reopened = Store::initialize(db.0.clone())?;
        let after = reopened
            .exploration(id.clone())
            .await?
            .expect("durable record");
        assert_eq!(after.status, PlanTurnStatus::Interrupted);
        assert_eq!(after.error_code, Some(PlanTurnErrorCode::HostInterrupted));
        assert_eq!(after.findings_text, "retained");
        assert_eq!(after.project_scope[0].commit.as_deref(), Some(pin.as_str()));
        let Acceptance::Replay(turn) = reopened.accept(request).await? else {
            panic!("terminal replay must not dispatch")
        };
        assert_eq!(turn.exploration_id.as_deref(), Some(id.as_str()));
        assert_eq!(turn.status, after.status);
        assert_eq!(turn.assistant_text, after.findings_text);
        assert_eq!(turn.error_code, after.error_code);
        assert_eq!(turn.project_scope, after.project_scope);
        let (queue, _commands) = tokio::sync::mpsc::channel(1);
        let harness = super::super::vibe::Harness::new(
            db.0.with_extension("runtime"),
            std::sync::Arc::new(|_, _, _| panic!("lookup must not invoke a runtime")),
        )
        .expect("test harness");
        let plan = super::super::Plan {
            store: reopened,
            queue,
            harness,
            active: Default::default(),
        };
        assert_eq!(plan.exploration(id.clone()).await, Ok(Some(after)));
        assert_eq!(plan.exploration(Uuid::new_v4().to_string()).await, Ok(None));
        open_existing(&db.0)?.execute_batch("ALTER TABLE explorations RENAME TO unavailable;")?;
        assert_eq!(
            plan.exploration(id).await,
            Err(sakti_protocol::PlanHttpErrorCode::StoreUnavailable)
        );
        Ok(())
    }
}
