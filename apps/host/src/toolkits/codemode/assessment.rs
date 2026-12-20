//! Read-only background assessments. The owning service validates and applies any result.
use super::{
    catalog::{doc, object},
    declarations::ToolDoc,
    paths::PathPolicy,
    port::{CodemodePortConfig, codemode_port, unavailable},
    roles::CodemodeRole,
    supervisor::{DomainDispatcher, NoopEvents, Supervisor},
};
use crate::{
    db::activity::Scope,
    harnesses::{Harnesses, toolkits::Submission},
};
use sakti_runtime_contract::{RunPort, RunRequest};
use serde_json::{Value, json};
use std::{future::Future, pin::Pin, sync::Arc};
use tokio::sync::watch;

pub(crate) fn current(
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

pub(crate) fn bind(
    host: &Harnesses,
    request: &RunRequest,
    mission: String,
    value: Submission,
) -> RunPort {
    let root = host.root();
    let Ok(supervisor) = Supervisor::new(&root) else {
        return unavailable();
    };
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
        domain: Some(Arc::new(Assessment(value))),
        index: None,
        events: Arc::new(NoopEvents),
        supervisor,
    };
    codemode_port(host, &request.attempt_id, request.selection.clone(), config)
}

struct Assessment(Submission);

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
                    "Submit one result from the supplied evidence.",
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
            self.0
                .result
                .set(args)
                .map_err(|_| "Assessment already submitted")?;
            Ok(json!({"submitted": true}))
        })
    }
}
