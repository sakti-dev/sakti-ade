use std::path::PathBuf;

use futures_util::TryStreamExt;
use reylo::sqlx::{self, Connection as _};
use sakti_protocol::{
    AgentConfiguration, AgentSelection, Exploration, PlanModels, PlanProject, PlanSnapshot,
    PlanTurn, PlanTurnErrorCode, PlanTurnStatus, Project, ProjectSnapshot, ProposalInput,
    SubmitPlanTurn,
};
use serde::de::DeserializeOwned;
use uuid::Uuid;

use super::native::{Checkpoint, NativePlan};
use crate::{agents, catalog, db, projects::Registration};

#[rustfmt::skip]
#[allow(dead_code, reason = "Reylo generates additional query methods")]
#[allow(clippy::clone_on_copy, reason = "Reylo 0.13 clones borrowed query parameters")]
#[path = "plan_queries.rs"]
pub(super) mod queries;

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
    pub(super) async fn initialize(path: PathBuf) -> sqlx::Result<Self> {
        let store = Self(path);
        let mut connection = store.connect().await?;
        let mut tx = connection.begin_with("BEGIN IMMEDIATE").await?;
        queries::seed_captain_identity::Query {
            mission_id: &Uuid::new_v4().to_string(),
        }
        .run(&mut *tx)
        .await?;
        queries::recover_explorations::Query.run(&mut *tx).await?;
        queries::recover_plan_turns::Query.run(&mut *tx).await?;
        tx.commit().await?;
        Ok(store)
    }

    pub(super) async fn connect(&self) -> sqlx::Result<sqlx::SqliteConnection> {
        db::connect_plan_or_agents(&self.0).await
    }

    pub(super) async fn physical_attempt(&self, request_id: &str) -> sqlx::Result<String> {
        let mut connection = self.connect().await?;
        super::recovery::physical_sqlx(&mut connection, request_id).await
    }

    pub(super) async fn projects(&self) -> sqlx::Result<ProjectSnapshot> {
        let mut connection = self.connect().await?;
        let projects = queries::list_projects::Query
            .run(&mut connection)
            .await?
            .into_iter()
            .map(|row| Project {
                project_id: row.project_id,
                name: row.name,
                root_path: row.root_path,
            })
            .collect();
        Ok(ProjectSnapshot { projects })
    }

    pub(super) async fn register(&self, entry: Registration) -> sqlx::Result<(bool, Project)> {
        let mut connection = self.connect().await?;
        let mut tx = connection.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(row) = (queries::find_project_by_common_dir::Query {
            common_dir: &entry.common,
        })
        .run(&mut *tx)
        .await?
        {
            tx.rollback().await?;
            return Ok((
                false,
                Project {
                    project_id: row.project_id,
                    name: row.name,
                    root_path: row.root_path,
                },
            ));
        }
        let project = Project {
            project_id: Uuid::new_v4().to_string(),
            name: entry.name,
            root_path: entry.root,
        };
        queries::insert_project::Query {
            project_id: &project.project_id,
            name: &project.name,
            root_path: &project.root_path,
            common_dir: &entry.common,
        }
        .run(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok((true, project))
    }

    pub(super) async fn snapshot(&self) -> sqlx::Result<PlanSnapshot> {
        let mut db = self.connect().await?;
        let mut tx = db.begin().await?;
        let rows = queries::list_plan_turns::Query.run(&mut *tx).await?;
        let mut turns = Vec::with_capacity(rows.len());
        for row in rows {
            turns.push(project_turn(&mut tx, row).await?);
        }
        let models = Some(PlanModels {
            scoped: selected_answer(&mut tx, false).await?.0,
            unscoped: selected_answer(&mut tx, true).await?.0,
        });
        tx.commit().await?;
        Ok(PlanSnapshot { turns, models })
    }

    pub(super) async fn exploration(&self, id: String) -> sqlx::Result<Option<Exploration>> {
        let mut connection = self.connect().await?;
        let mut tx = connection.begin().await?;
        let Some(row) = (queries::exploration_detail::Query {
            exploration_id: &id,
        })
        .run(&mut *tx)
        .await?
        else {
            return Ok(None);
        };
        let project_scope = read_project_scope(&mut tx, &id).await?;
        let error_code = sqlx_plan_error(row.error_code, row.index_unavailable)?;
        let exploration = Exploration {
            exploration_id: row.exploration_id,
            request_id: row.request_id,
            status: parse_enum(row.status).map_err(|error| sqlx::Error::Decode(Box::new(error)))?,
            findings_text: row.findings_text,
            error_code,
            error_project_id: row.error_project_id,
            project_scope,
        };
        tx.commit().await?;
        Ok(Some(exploration))
    }

    pub(super) async fn accept(&self, submission: SubmitPlanTurn) -> sqlx::Result<Acceptance> {
        let root = self
            .0
            .parent()
            .ok_or_else(|| sqlx::Error::Protocol("Missing Host data directory".into()))?;
        let scope = canonical_scope(&submission.project_ids);
        // Catalog discovery reads the Host filesystem. Keep it outside the write transaction.
        let explicit = submission.agent_selection.is_some();
        let catalog = if explicit {
            let root = root.to_owned();
            Some(
                tokio::task::spawn_blocking(move || catalog::catalog(&root))
                    .await
                    .map_err(std::io::Error::other)?,
            )
        } else {
            None
        };
        let mut db = self.connect().await?;
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        let existing = queries::get_plan_turn::Query {
            request_id: &submission.request_id,
        }
        .run(&mut *tx)
        .await?;
        if let Some(row) = existing {
            let turn = project_turn(&mut tx, row.into()).await?;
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
            let Some(row) = (queries::get_plan_project_name::Query { project_id: &id })
                .run(&mut *tx)
                .await?
            else {
                return Ok(Acceptance::UnknownProject);
            };
            project_scope.push(PlanProject {
                project_id: id,
                name: row.name,
                commit: None,
            });
        }
        if queries::plan_is_running::Query.run(&mut *tx).await?.running {
            return Ok(Acceptance::Busy);
        }

        // Freeze the selected preferences in the same transaction as acceptance.
        let (answer, configured) =
            if let (Some(selection), Some(catalog)) = (&submission.agent_selection, &catalog) {
                if !agents::plan_selection_available(&mut tx, catalog, selection).await? {
                    return Ok(Acceptance::AgentSelectionUnavailable);
                }
                (selection.clone(), true)
            } else {
                let result = selected_answer(&mut tx, project_scope.is_empty()).await?;
                if !agents::plan_runtime_enabled(&mut tx, &result.0.configuration.agent_id).await? {
                    return Ok(Acceptance::AgentSelectionUnavailable);
                }
                result
            };
        let request_id = submission.request_id.as_str();
        queries::insert_plan_turn::Query {
            request_id,
            user_text: &submission.text,
        }
        .run(&mut *tx)
        .await?;
        queries::insert_captain_attempt::Query { request_id }
            .run(&mut *tx)
            .await?;
        let encoded =
            serde_json::to_string(&answer).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
        queries::insert_plan_answer_selection::Query {
            request_id,
            selection_json: &encoded,
            configured: i64::from(configured),
            explicit: i64::from(explicit),
        }
        .run(&mut *tx)
        .await?;
        let exploration_id = if project_scope.is_empty() {
            None
        } else {
            let id = Uuid::new_v4().to_string();
            queries::insert_exploration::Query {
                exploration_id: &id,
                request_id,
            }
            .run(&mut *tx)
            .await?;
            for project in &project_scope {
                queries::insert_exploration_project::Query {
                    exploration_id: &id,
                    project_id: &project.project_id,
                    name: &project.name,
                }
                .run(&mut *tx)
                .await?;
            }
            Some(id)
        };
        tx.commit().await?;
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
    }

    pub(super) async fn location(&self, project_id: String) -> sqlx::Result<(PathBuf, PathBuf)> {
        let mut connection = self.connect().await?;
        let row = queries::project_location::Query {
            project_id: &project_id,
        }
        .run(&mut connection)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;
        Ok((row.root_path.into(), row.common_dir.into()))
    }

    pub(super) async fn pin(
        &self,
        id: String,
        project: String,
        commit: String,
    ) -> sqlx::Result<()> {
        let mut connection = self.connect().await?;
        sqlx_updated(
            queries::pin_exploration_project::Query {
                request_id: &id,
                project_id: &project,
                commit_id: &commit,
            }
            .run(&mut connection)
            .await?,
        )
    }

    pub(super) async fn append(&self, request_id: &str, chunk: &str) -> sqlx::Result<()> {
        let mut connection = self.connect().await?;
        let mut tx = connection.begin_with("BEGIN IMMEDIATE").await?;
        sqlx_updated(
            queries::append_plan_turn::Query { request_id, chunk }
                .run(&mut *tx)
                .await?,
        )?;
        if let Some(row) = (queries::exploration_for_turn::Query { request_id })
            .run(&mut *tx)
            .await?
        {
            sqlx_updated(
                queries::append_exploration::Query {
                    exploration_id: &row.exploration_id,
                    chunk,
                }
                .run(&mut *tx)
                .await?,
            )?;
        }
        tx.commit().await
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
    ) -> sqlx::Result<()> {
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
        let mut connection = self.connect().await?;
        let mut tx = connection.begin_with("BEGIN IMMEDIATE").await?;
        let exploration = queries::exploration_for_turn::Query {
            request_id: &request_id,
        }
        .run(&mut *tx)
        .await?;
        // Check for cancellation after waiting for the write transaction.
        let (status, code) = if error.is_none() && *stop.borrow() {
            ("interrupted", Some("host_interrupted"))
        } else {
            (status, code)
        };
        if project.is_some() && exploration.is_none() {
            return Err(sqlx::Error::Protocol(
                "Project failure outside an exploration".into(),
            ));
        }
        sqlx_updated(
            queries::finish_plan_turn::Query {
                request_id: &request_id,
                status,
                error_code: code,
                error_project_id: project.as_deref(),
            }
            .run(&mut *tx)
            .await?,
        )?;
        if error == Some(IndexUnavailable) {
            queries::add_plan_index_failure::Query {
                request_id: &request_id,
            }
            .run(&mut *tx)
            .await?;
        }
        let operation = queries::physical_captain_attempt::Query {
            request_id: &request_id,
        }
        .run(&mut *tx)
        .await?;
        let turn_id = operation
            .as_ref()
            .map_or(request_id.as_str(), |row| row.attempt_id.as_str());
        let ended_ms = i64::try_from(db::activity::now())
            .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
        queries::finish_plan_activity::Query { turn_id, ended_ms }
            .run(&mut *tx)
            .await?;
        if (!*stop.borrow() && code != Some("host_interrupted")) || *shutdown.borrow() {
            // Only root shutdown is an explicitly recoverable interruption.
            super::recovery::save_witness(&mut tx, &request_id, status, code, &native).await?;
        }
        if let Some(row) = exploration {
            // The composite FK checks that the Project error identifies a saved member.
            sqlx_updated(
                queries::finish_exploration::Query {
                    exploration_id: &row.exploration_id,
                    status,
                    error_code: code,
                    error_project_id: project.as_deref(),
                }
                .run(&mut *tx)
                .await?,
            )?;
        }
        // A completed origin and its preparation decision become visible together.
        if status == "completed" {
            if let Some(checkpoint) = native.completed.get() {
                let body = serde_json::to_string(checkpoint)
                    .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
                queries::clear_plan_checkpoints::Query.run(&mut *tx).await?;
                queries::save_plan_checkpoint::Query {
                    request_id: &request_id,
                    checkpoint: &body,
                }
                .run(&mut *tx)
                .await?;
                super::recovery::advance(&mut tx, &request_id, &native).await?;
            }
            match decision {
                Decision::Automatic => {}
                Decision::Propose(input) => {
                    let body = serde_json::to_string(&input)
                        .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
                    queries::save_plan_proposal::Query {
                        request_id: &request_id,
                        proposal: &body,
                    }
                    .run(&mut *tx)
                    .await?;
                }
                Decision::Skip => {
                    queries::skip_mission_preparation::Query {
                        request_id: Some(&request_id),
                    }
                    .run(&mut *tx)
                    .await?;
                }
            }
        }
        tx.commit().await
    }

    pub(super) async fn answer(
        &self,
        request_id: String,
        unscoped: bool,
    ) -> sqlx::Result<Option<(AgentSelection, Option<Checkpoint>)>> {
        let mut connection = self.connect().await?;
        let mut tx = connection.begin().await?;
        let decode_error = |error| sqlx::Error::Decode(Box::new(error));
        let row = queries::answer_selection::Query {
            request_id: &request_id,
        }
        .run(&mut *tx)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;
        let selected: AgentSelection =
            serde_json::from_str(&row.selection_json).map_err(decode_error)?;
        if let Some(id) = &selected.profile_id {
            let stored = queries::answer_profile::Query { profile_id: id }
                .run(&mut *tx)
                .await?;
            let profile = stored
                .map(|row| serde_json::from_str::<AgentConfiguration>(&row.configuration))
                .transpose()
                .map_err(decode_error)?;
            if profile.as_ref() != Some(&selected.configuration) {
                return Ok(None);
            }
        }
        let mut previous = None;
        if unscoped && let Some(row) = queries::last_plan_checkpoint::Query.run(&mut *tx).await? {
            let (saved, mut requested) =
                decode_checkpoint(&row.checkpoint, row.selection_json.as_deref())
                    .map_err(decode_error)?;
            if selected == requested || selected == saved.selection {
                // Vibe records the effective model even when the selected
                // default had model=null. Only that one refinement is legal.
                if requested.configuration.model.is_none() {
                    requested
                        .configuration
                        .model
                        .clone_from(&saved.selection.configuration.model);
                }
                if requested != saved.selection {
                    return Ok(None);
                }
                previous = Some(saved);
            }
        }
        tx.commit().await?;
        Ok(Some((selected, previous)))
    }

    pub(super) async fn context(&self, current_id: String) -> sqlx::Result<Vec<(String, String)>> {
        let mut db = self.connect().await?;
        history_sqlx(&mut db, &current_id).await
    }
}

pub(super) async fn turn_by_request_id(
    db: &mut sqlx::SqliteConnection,
    request_id: &str,
) -> sqlx::Result<PlanTurn> {
    let row = queries::get_plan_turn::Query { request_id }
        .run(&mut *db)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;
    project_turn(db, row.into()).await
}

pub(super) fn decode_json<T: DeserializeOwned>(raw: &str) -> sqlx::Result<T> {
    serde_json::from_str(raw).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

fn decode_checkpoint(
    checkpoint: &str,
    selection: Option<&str>,
) -> serde_json::Result<(Checkpoint, AgentSelection)> {
    let saved: Checkpoint = serde_json::from_str(checkpoint)?;
    let selection = selection
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_else(|| saved.selection.clone());
    Ok((saved, selection))
}

async fn selected_answer(
    db: &mut sqlx::SqliteConnection,
    unscoped: bool,
) -> sqlx::Result<(AgentSelection, bool)> {
    if let Some(selection) = agents::current_plan_preference(db).await? {
        return Ok((selection, true));
    }
    // Preserve the operator default across restarts. Clearing an explicit
    // override must never inherit that cleared selection.
    if unscoped && let Some(row) = queries::last_plan_checkpoint::Query.run(db).await? {
        let (saved, _) = decode_checkpoint(&row.checkpoint, row.selection_json.as_deref())
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
        if row.configured == 0 {
            return Ok((saved.selection, false));
        }
    }
    Ok((super::vibe::answer_selection(), false))
}

impl From<queries::get_plan_turn::Row> for queries::list_plan_turns::Row {
    fn from(row: queries::get_plan_turn::Row) -> Self {
        Self {
            request_id: row.request_id,
            status: row.status,
            user_text: row.user_text,
            assistant_text: row.assistant_text,
            error_code: row.error_code,
            error_project_id: row.error_project_id,
            exploration_id: row.exploration_id,
            selection_json: row.selection_json,
            operation_id: row.operation_id,
            index_unavailable: row.index_unavailable,
        }
    }
}

async fn project_turn(
    db: &mut sqlx::SqliteConnection,
    row: queries::list_plan_turns::Row,
) -> sqlx::Result<PlanTurn> {
    let status = parse_enum(row.status).map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
    let activity = db::activity::read_sqlx(
        db,
        db::activity::Scope::Plan,
        &row.operation_id,
        status == PlanTurnStatus::Running,
    )
    .await?;
    let project_scope = match &row.exploration_id {
        Some(id) => read_project_scope(db, id).await?,
        None => Vec::new(),
    };
    Ok(PlanTurn {
        runtime_operation_id: (row.operation_id != row.request_id).then_some(row.operation_id),
        request_id: row.request_id,
        status,
        activity,
        user_text: row.user_text,
        assistant_text: row.assistant_text,
        error_code: sqlx_plan_error(row.error_code, row.index_unavailable)?,
        error_project_id: row.error_project_id,
        project_scope,
        exploration_id: row.exploration_id,
        agent_selection: row
            .selection_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))?,
    })
}

async fn read_project_scope(
    db: &mut sqlx::SqliteConnection,
    id: &str,
) -> sqlx::Result<Vec<PlanProject>> {
    Ok(queries::exploration_scope::Query { exploration_id: id }
        .run(db)
        .await?
        .into_iter()
        .map(|project| PlanProject {
            project_id: project.project_id,
            name: project.name,
            commit: project.commit_id,
        })
        .collect())
}

fn sqlx_plan_error(
    code: Option<String>,
    index_unavailable: bool,
) -> sqlx::Result<Option<PlanTurnErrorCode>> {
    match code {
        Some(code) if code == "harness_unavailable" && index_unavailable => {
            Ok(Some(PlanTurnErrorCode::IndexUnavailable))
        }
        Some(code) => parse_enum(code)
            .map(Some)
            .map_err(|error| sqlx::Error::Decode(Box::new(error))),
        None => Ok(None),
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

fn sqlx_updated(rows: u64) -> sqlx::Result<()> {
    if rows == 1 {
        Ok(())
    } else {
        Err(sqlx::Error::RowNotFound)
    }
}

pub(super) async fn history_sqlx(
    db: &mut sqlx::SqliteConnection,
    current_id: &str,
) -> sqlx::Result<Vec<(String, String)>> {
    // Historical empty UI scope means "all registered then", not "no Project data".
    // Use the actual mount set captured for each turn, not today's registry as yesterday's.
    let query = queries::plan_context::Query { current_id };
    let mut rows = query.stream(db);
    let mut remaining = CONTEXT_BYTES;
    let mut pairs = Vec::new();
    while let Some(row) = rows.try_next().await? {
        let bytes = row.user_text.len() + row.assistant_text.len();
        if bytes > remaining {
            break;
        }
        remaining -= bytes;
        pairs.push((row.user_text, row.assistant_text));
    }
    pairs.reverse();
    Ok(pairs)
}

fn parse_enum<T: DeserializeOwned>(text: String) -> Result<T, serde::de::value::Error> {
    T::deserialize(serde::de::value::StringDeserializer::<
        serde::de::value::Error,
    >::new(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Database(PathBuf);

    impl Database {
        async fn create() -> Result<(Self, Store), Box<dyn std::error::Error>> {
            let path = std::env::temp_dir().join(format!("sakti-plan-{}.sqlite3", Uuid::new_v4()));
            let mut db = db::connect_sqlite(&path, db::Policy::ServiceStartup).await?;
            sqlx::raw_sql(concat!(
                include_str!("../../reylo/migrations/init.sql"),
                include_str!("../../reylo/migrations/20261222162100_seed_host_settings.sql"),
            ))
            .execute(&mut db)
            .await?;
            drop(db);
            let store = Store::initialize(path.clone()).await?;
            Ok((Self(path), store))
        }
    }

    impl Drop for Database {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
            let _ = std::fs::remove_dir_all(self.0.with_extension("runtime"));
        }
    }

    async fn register(store: &Store, name: &str) -> sqlx::Result<String> {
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
    async fn plan_freezes_selection_and_restarts_only_matching_sessions()
    -> Result<(), Box<dyn std::error::Error>> {
        let (file, store) = Database::create().await?;
        let mut db = store.connect().await?;
        let profile = Uuid::new_v4().to_string();
        let choice = serde_json::json!({"profile_id":profile,"configuration":{
            "agent_id":"pi","model":"example/one","options":{"thought_level":"high"}
        }});
        sqlx::query(
            "INSERT INTO agents_profiles(profile_id,name,configuration) VALUES(?,'fixture',?)",
        )
        .bind(&profile)
        .bind(choice["configuration"].to_string())
        .execute(&mut db)
        .await?;
        sqlx::query("INSERT INTO agent_role_preferences VALUES('plan',?)")
            .bind(choice.to_string())
            .execute(&mut db)
            .await?;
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
        sqlx::query("UPDATE agent_role_preferences SET selection_json=?")
            .bind(other.to_string())
            .execute(&mut db)
            .await?;
        let (accepted, prior) = store.answer(first.request_id.clone(), true).await?.unwrap();
        assert_eq!(serde_json::to_value(&accepted).unwrap(), choice);
        assert!(prior.is_none());
        sqlx::query("UPDATE agents_profiles SET configuration=?")
            .bind(other["configuration"].to_string())
            .execute(&mut db)
            .await?;
        assert!(
            store
                .answer(first.request_id.clone(), true)
                .await?
                .is_none()
        );
        sqlx::query("UPDATE agents_profiles SET configuration=?")
            .bind(choice["configuration"].to_string())
            .execute(&mut db)
            .await?;
        sqlx::query(
            "UPDATE plan_turns SET status='completed',assistant_text='ACK' WHERE request_id=?",
        )
        .bind(&first.request_id)
        .execute(&mut db)
        .await?;
        let legacy = serde_json::json!({"selection":choice,"profile":"digest",
            "binding_salt":"salt","session_id":"opaque","history":"legacy"});
        sqlx::query("INSERT INTO plan_native_checkpoints VALUES(?,?)")
            .bind(&first.request_id)
            .bind(legacy.to_string())
            .execute(&mut db)
            .await?;
        let store = Store::initialize(file.0.clone()).await?;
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
        let store = Store::initialize(file.0.clone()).await?;
        sqlx::query("UPDATE agent_role_preferences SET selection_json=?")
            .bind(choice.to_string())
            .execute(&mut db)
            .await?;
        let matching = submit();
        store.accept(matching.clone()).await?;
        let (_, resume) = store.answer(matching.request_id, true).await?.unwrap();
        assert_eq!(resume.unwrap().session_id, "opaque");
        Ok(())
    }

    #[tokio::test]
    async fn index_failure_commits_without_losing_the_accepted_message()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_db, store) = Database::create().await?;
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
    async fn scoped_updates_roll_back_together_and_replay_never_repins()
    -> Result<(), Box<dyn std::error::Error>> {
        let (db, store) = Database::create().await?;
        let mut conn = store.connect().await?;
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
        sqlx::raw_sql(
            "CREATE TRIGGER fail_findings BEFORE UPDATE OF findings_text ON explorations
             BEGIN SELECT RAISE(ABORT, 'simulated write failure'); END;",
        )
        .execute(&mut conn)
        .await?;
        assert!(store.append(&request_id, "do not persist").await.is_err());
        sqlx::raw_sql("DROP TRIGGER fail_findings;")
            .execute(&mut conn)
            .await?;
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

        let reopened = Store::initialize(db.0.clone()).await?;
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
        sqlx::raw_sql("ALTER TABLE explorations RENAME TO unavailable;")
            .execute(&mut conn)
            .await?;
        assert_eq!(
            plan.exploration(id).await,
            Err(sakti_protocol::PlanHttpErrorCode::StoreUnavailable)
        );
        Ok(())
    }
}
