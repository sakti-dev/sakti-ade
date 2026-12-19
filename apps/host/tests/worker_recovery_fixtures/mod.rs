//! Real v12 ledger, no Worker or provider. Deliberately do not install chat.
use crate::{
    builds::git,
    lifecycle_contract::{AttemptKey, BuildKey},
    worker_attempt_details_fixtures::*,
    worker_recovery,
};
use rusqlite::{Connection, params};
use sakti_runtime_contract::{
    DispatchState, RunCompletion, RunErrorCode, RunEvent, RunFailure, RunPort, RunRequest,
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
    time::timeout,
};

pub const ASK: &str =
    r#"{"action":"ask_user","reason":"Review the failed check.","suggested_direction":null}"#;
pub const DEADLINE: Duration = Duration::from_secs(5);

pub fn cases() -> Vec<Value> {
    serde_json::from_str(include_str!(
        "../../../../tests/fixtures/protocol/worker-recovery/cases.json"
    ))
    .unwrap()
}

pub fn path() -> String {
    cases()[0]["path"].as_str().unwrap().to_owned()
}

pub fn keys() -> (BuildKey, AttemptKey) {
    (
        BuildKey {
            mission_id: M.into(),
            build_id: B.into(),
            spec_revision: 1,
        },
        AttemptKey {
            build_id: B.into(),
            project_id: P.into(),
            slice_id: "api".into(),
            attempt_id: A.into(),
        },
    )
}

pub fn fixture() -> Fixture {
    let mut f = Fixture::new();
    let db = &f.db;
    db.execute_batch(include_str!("../../sql/migrations/012-selection.sql"))
        .unwrap();
    db.execute_batch("PRAGMA user_version=12;").unwrap();
    graph(db, M, B);
    graph(db, N, OTHER);
    db.execute(
        "INSERT INTO projects VALUES(?,'test','/repo','/repo/.git')",
        [P],
    )
    .unwrap();
    let project = json!({"project_id":P,"name":"test","base_branch":"refs/heads/main",
        "base_commit":"a".repeat(40)});
    db.execute(
        "UPDATE mission_members SET project_json=?",
        [project.to_string()],
    )
    .unwrap();
    let location = json!({"root":"/repo","common":"/repo/.git","root_id":"1:2","common_id":"1:3"});
    db.execute(
        "UPDATE build_members SET location=?",
        [location.to_string()],
    )
    .unwrap();
    let content = json!({"markdown":SECRET,"projects":[]});
    let spec = json!({"mission_id":M,"revision":1,"origin":"user",
        "source_turn_id":null,"content":content});
    db.execute(
        "UPDATE build_authorizations SET specification=? WHERE build_id=?",
        params![spec.to_string(), B],
    )
    .unwrap();
    db.execute(
        "INSERT INTO specify_revisions VALUES(?,1,'user',NULL,?)",
        params![M, content.to_string()],
    )
    .unwrap();
    db.execute("INSERT INTO specify_approvals VALUES(?,1)", [M])
        .unwrap();
    // Override only the Worker; the Leader must still use the approved PI profile.
    let declared = json!({"agent_id":"codex","model":null,"options":{}});
    let graph = json!({"slices":[
        {"id":"desktop","title":"Desktop","objective":SECRET,"project_id":P,"depends_on":[]},
        {"id":"api","title":"API check","objective":SECRET,"project_id":P,
         "depends_on":["desktop"],"worker":declared}
    ]});
    db.execute("DELETE FROM slice_generations WHERE build_id=?", [B])
        .unwrap();
    db.execute(
        "INSERT INTO slice_generations VALUES(?,?,'ready',NULL,?)",
        params![B, id(), graph.to_string()],
    )
    .unwrap();
    let dependency = id();
    reserve(db, "desktop", &dependency, None);
    worker(db, B, "desktop", &dependency, "completed", None);
    bind(db, "desktop", &dependency);
    db.execute(
        "INSERT INTO lifecycle_completed_attempts VALUES(?,?)",
        params![dependency, "a".repeat(40)],
    )
    .unwrap();
    db.execute(
        "INSERT INTO lifecycle_integrations VALUES(?,'desktop',?,?,?,?)",
        params![B, P, dependency, "a".repeat(40), "a".repeat(40)],
    )
    .unwrap();
    reserve(db, "api", A, None);
    db.execute(
        "INSERT INTO lifecycle_worker_attempts
         SELECT attempt_id,build_id,slice_id,project_id,base_commit,branch,path,directory_id,
                'failed',3,'ask_for_approval','protocol_error' FROM slice_attempts WHERE attempt_id=?",
        [A],
    )
    .unwrap();
    db.execute(
        "INSERT INTO worker_control(attempt_id,selection_json,safe) VALUES(?,?,0)",
        params![
            A,
            json!({"profile_id":null,"configuration":declared}).to_string()
        ],
    )
    .unwrap();
    bind(db, "api", A);
    let op = run(db, A, 2, Some("protocol_error"));
    db.execute(
        "UPDATE worker_runs SET dispatch='dispatched',process_group=321,output='check failed'
         WHERE operation_id=?",
        [op],
    )
    .unwrap();
    worker(db, B, "api", F, "failed", Some("protocol_error"));
    run(db, F, 2, Some("protocol_error")); // historical, private sentinel output
    db.execute_batch(worker_recovery::SCHEMA).unwrap();
    f.app = worker_recovery::router(f.root.clone());
    f
}

pub fn retry(db: &Connection) {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         DELETE FROM lifecycle_current_workers WHERE slice_id='api';
         DELETE FROM slice_attempts WHERE slice_id='api';",
    )
    .unwrap();
    reserve(db, "api", R, None);
    worker(db, B, "api", R, "prepared", None);
    bind(db, "api", R);
    db.execute_batch("COMMIT").unwrap();
}

pub fn count(db: &Connection) -> i64 {
    db.query_row("SELECT count(*) FROM worker_recovery_notices", [], |r| {
        r.get(0)
    })
    .unwrap()
}

pub fn state(db: &Connection) -> String {
    db.query_row(
        "SELECT state FROM worker_recovery_notices WHERE attempt_id=?",
        [A],
        |r| r.get(0),
    )
    .unwrap()
}

pub async fn wait_state(db: &Connection, target: &str) {
    timeout(DEADLINE, async {
        while count(db) == 0 || state(db) != target {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

type Reply = Result<String, DispatchState>;
type Call = (RunRequest, oneshot::Sender<Reply>);

pub struct Pump {
    calls: mpsc::UnboundedReceiver<Call>,
    stop: watch::Sender<bool>,
    pub task: JoinHandle<Result<(), String>>,
}

impl Pump {
    pub fn start(f: &Fixture) -> Self {
        let (out, calls) = mpsc::unbounded_channel::<Call>();
        let bind =
            move |_: &RunRequest, capture: crate::harnesses::toolkits::Submitted| -> RunPort {
                let out = out.clone();
                Arc::new(move |req, events, stop| {
                    let capture = capture.clone();
                    let out = out.clone();
                    Box::pin(async move {
                        let (tx, rx) = oneshot::channel::<Reply>();
                        out.send((req, tx)).unwrap();
                        let reply = tokio::select! {
                            _ = git::stopped(stop) => Err(DispatchState::Dispatched),
                            res = rx => res.unwrap(),
                        };
                        let raw = reply.map_err(|dispatch| RunFailure {
                            code: RunErrorCode::Unavailable,
                            dispatch,
                        })?;
                        if let Ok(args) = serde_json::from_str(&raw) {
                            let _ = capture.set(args);
                        }
                        for text in [" ", raw.as_str()] {
                            events
                                .send(RunEvent::TextDelta(text.to_owned()))
                                .await
                                .unwrap();
                        }
                        Ok(RunCompletion {
                            provider_session_id: Some(SECRET.into()),
                        })
                    })
                })
            };
        let (stop, rx) = watch::channel(false);
        let task = tokio::spawn(worker_recovery::run_pending(f.root.clone(), bind, rx));
        Self { calls, stop, task }
    }

    pub async fn call(&mut self) -> Call {
        timeout(DEADLINE, self.calls.recv()).await.unwrap().unwrap()
    }

    pub async fn end(mut self) {
        self.stop.send_replace(true);
        timeout(DEADLINE, self.task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(self.calls.try_recv().is_err(), "extra dispatch");
    }
}
