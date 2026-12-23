//! Read-only background assessments. The owning service validates and applies any result.
use super::{
    catalog::{doc, object},
    declarations::ToolDoc,
    paths::PathPolicy,
    port::{CodemodePortConfig, codemode_port_with_session, unavailable},
    roles::CodemodeRole,
    supervisor::{DomainDispatcher, NoopEvents, Supervisor},
};
use crate::{
    db::activity::Scope,
    harnesses::{Harnesses, toolkits::Submission},
};
use reylo::sqlx::{self, SqliteConnection};
use sakti_runtime_contract::prompts::tools as tool_prompts;
use sakti_runtime_contract::{RunPort, RunRequest};
use serde_json::{Value, json};
use std::{future::Future, pin::Pin, sync::Arc};
use tokio::sync::watch;

const LEGACY_CURRENT: &str = "SELECT EXISTS(
           SELECT 1 FROM mission_merge_operations
           WHERE operation_id=?1 AND mission_id=?2 AND state='running' AND repair_project IS NOT NULL
           UNION ALL
           SELECT 1 FROM worker_recovery_notices n
           JOIN lifecycle_worker_attempts w USING(attempt_id)
           JOIN lifecycle_state l USING(build_id)
           JOIN build_authorizations b USING(build_id)
           WHERE n.notice_id=?1 AND b.mission_id=?2 AND n.state='dispatching'
           AND w.version=n.worker_version AND l.version=n.phase_version
           AND l.phase='build' AND l.resume_required=0)";

async fn legacy_current_sqlx(
    db: &mut SqliteConnection,
    operation: &str,
    mission: &str,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(LEGACY_CURRENT)
        .bind(operation)
        .bind(mission)
        .fetch_one(db)
        .await
}

mod journal;
mod recovery;
use journal::Task;
pub(crate) use journal::{Assignment, Owner, Owners, approved_inputs_sqlx, install};
pub(crate) use recovery::{list_workspace_recovery, resume_workspace_recovery};

pub(crate) async fn current_bound_sqlx(
    db: &mut SqliteConnection,
    operation: &str,
    target: &str,
    selection: &sakti_protocol::AgentSelection,
    owners: Option<&Owners>,
) -> sqlx::Result<bool> {
    match owners {
        Some(owners) => journal::current_sqlx(db, owners, operation, target, selection).await,
        None => legacy_current_sqlx(db, operation, target).await,
    }
}

// Isolated callers keep their original role and per-operation cwd. A production Host with owners
// installed cannot fall back here if a parent is missing or its authorization changes.
pub(crate) fn bind(
    host: &Harnesses,
    request: &RunRequest,
    mission: String,
    value: Submission,
) -> RunPort {
    let Some(owners) = host.0.assessment_owners.get().copied() else {
        return direct(host, request, mission, value, None);
    };
    journal::initial(host.clone(), owners, request.clone(), mission, value)
}

fn direct(
    host: &Harnesses,
    request: &RunRequest,
    mission: String,
    value: Submission,
    run: Option<(Task, crate::plan::native::NativePlan)>,
) -> RunPort {
    let root = host.root();
    let Ok(supervisor) = Supervisor::new(&root) else {
        return unavailable();
    };
    let (task, plan) = run.map_or((None, None), |(t, p)| (Some(t), Some(p)));
    let config = CodemodePortConfig {
        scope: Scope::Specify,
        conversation_id: mission,
        turn_id: request.attempt_id.clone(),
        policy: Arc::new(PathPolicy {
            role: CodemodeRole::Assessment,
            host_data_dir: root,
            home_dir: None,
            projects: vec![],
            other_registered_project_roots: vec![],
            allowed_external_roots: Some(vec![]),
        }),
        registry: Arc::default(),
        domain: Some(Arc::new(Assessment(value, task))),
        index: None,
        events: Arc::new(NoopEvents),
        supervisor,
    };
    codemode_port_with_session(
        host,
        &request.attempt_id,
        request.selection.clone(),
        config,
        plan,
    )
}

struct Assessment(Submission, Option<Task>);

impl DomainDispatcher for Assessment {
    fn names(&self, role: CodemodeRole) -> Vec<String> {
        if role == CodemodeRole::Assessment {
            vec![self.0.name.into()]
        } else {
            vec![]
        }
    }

    fn docs(&self, role: CodemodeRole) -> Vec<ToolDoc> {
        self.names(role)
            .into_iter()
            .map(|name| {
                doc(
                    &name,
                    name.split_once('.').map(|(ns, _)| ns),
                    self.0.description,
                    tool_prompts::assessment::RESULT_RULE,
                    "{}",
                    self.0.schema.clone(),
                    object("submitted:b"),
                )
            })
            .collect()
    }

    fn dispatch<'a>(
        &'a self,
        role: CodemodeRole,
        name: &'a str,
        args: Value,
        stop: watch::Receiver<bool>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(async move {
            if *stop.borrow()
                || stop.has_changed().is_err()
                || role != CodemodeRole::Assessment
                || name != self.0.name
                || self.0.human_approval
                || !(self.0.validate)(&args)
            {
                return Err("Invalid assessment submission".into());
            }
            if let Some(task) = &self.1 {
                task.submit(args.clone(), stop.clone()).await?;
            }
            self.0
                .result
                .set(args)
                .map_err(|_| "Assessment already submitted")?;
            Ok(json!({"submitted": true}))
        })
    }
}

const HISTORY_INSTALLED: &str =
    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='assessment_attempts')";
const HISTORY_ROWS: &str = "SELECT a.id,a.previous,a.state,a.partial FROM assessment_attempts a JOIN assessment_sessions s ON s.id=a.session
        WHERE s.parent=? ORDER BY a.rowid";

// Older standalone fixtures can open before this feature is installed. No raw prompts,
// provider history, credentials, instructions or private protocol frames appear here.
pub(crate) async fn history_sqlx(
    db: &mut SqliteConnection,
    parent: &str,
) -> sqlx::Result<Vec<Value>> {
    let installed: bool = sqlx::query_scalar(HISTORY_INSTALLED)
        .fetch_one(&mut *db)
        .await?;
    if !installed {
        return Ok(vec![]);
    }
    let rows: Vec<(String, Option<String>, String, String)> = sqlx::query_as(HISTORY_ROWS)
        .bind(parent)
        .fetch_all(db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(attempt_id, previous_attempt_id, state, text)| {
            json!({
                "attempt_id": attempt_id,
                "previous_attempt_id": previous_attempt_id,
                "state": state,
                "text": text,
            })
        })
        .collect())
}

pub(crate) async fn parkable(host: &Harnesses, parent: String) -> bool {
    let Ok(mut db) =
        crate::db::connect_sqlite(&journal::db_path(&host.root()), crate::db::Policy::Delivery)
            .await
    else {
        return false;
    };
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM assessment_sessions s JOIN assessment_attempts a ON a.id=s.active AND a.session=s.id
         WHERE s.parent=? AND s.kind='merge' AND a.state='interrupted' AND a.witness IS NOT NULL AND a.submission IS NULL AND a.partial='')",
    )
    .bind(parent)
    .fetch_one(&mut db)
    .await
    .unwrap_or(false)
}
