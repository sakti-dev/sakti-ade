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
use sakti_runtime_contract::prompts::tools as tool_prompts;
use sakti_runtime_contract::{RunPort, RunRequest};
use serde_json::{Value, json};
use std::{future::Future, pin::Pin, sync::Arc};
use tokio::sync::watch;

fn legacy_current(
    db: &rusqlite::Connection,
    operation: &str,
    mission: &str,
) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(
           SELECT 1 FROM mission_merge_operations
           WHERE operation_id=?1 AND mission_id=?2 AND state='running' AND repair_project IS NOT NULL
           UNION ALL
           SELECT 1 FROM worker_recovery_notices n
           JOIN lifecycle_worker_attempts w USING(attempt_id)
           JOIN lifecycle_state l USING(build_id)
           JOIN build_authorizations b USING(build_id)
           WHERE n.notice_id=?1 AND b.mission_id=?2 AND n.state='dispatching'
           AND w.version=n.worker_version AND l.version=n.phase_version
           AND l.phase='build' AND l.resume_required=0)",
        [operation, mission],
        |row| row.get(0),
    )
}

mod journal;
mod recovery;
use journal::Task;
pub(crate) use journal::{Assignment, Owner, Owners, approved_inputs, install};
pub(crate) use recovery::{list_workspace_recovery, resume_workspace_recovery};
pub(crate) fn current_bound(
    db: &rusqlite::Connection,
    operation: &str,
    target: &str,
    selection: &sakti_protocol::AgentSelection,
    owners: Option<&Owners>,
) -> rusqlite::Result<bool> {
    match owners {
        Some(owners) => journal::current(db, owners, operation, target, selection),
        None => legacy_current(db, operation, target),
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

// Older standalone fixtures can open before this feature is installed. No raw prompts,
// provider history, credentials, instructions or private protocol frames appear here.
pub(crate) fn history(db: &rusqlite::Connection, parent: &str) -> rusqlite::Result<Vec<Value>> {
    let installed:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='assessment_attempts')",[],|r|r.get(0))?;
    if !installed {
        return Ok(vec![]);
    }
    db.prepare("SELECT a.id,a.previous,a.state,a.partial FROM assessment_attempts a JOIN assessment_sessions s ON s.id=a.session
        WHERE s.parent=? ORDER BY a.rowid")?.query_map([parent],|r|Ok(json!({"attempt_id":r.get::<_,String>(0)?,
            "previous_attempt_id":r.get::<_,Option<String>>(1)?,"state":r.get::<_,String>(2)?,"text":r.get::<_,String>(3)?})))?.collect()
}

pub(crate) async fn parkable(host: &Harnesses, parent: String) -> bool {
    journal::sql(host.root(),move |c| c.query_row(
        "SELECT EXISTS(SELECT 1 FROM assessment_sessions s JOIN assessment_attempts a ON a.id=s.active AND a.session=s.id
         WHERE s.parent=? AND s.kind='merge' AND a.state='interrupted' AND a.witness IS NOT NULL AND a.submission IS NULL AND a.partial='')",
        [parent],|r|r.get(0))).await.unwrap_or(false)
}
