//! Real v12 ledger, no Worker or provider. Deliberately do not install chat.
use crate::{
    builds::git,
    lifecycle_contract::{AttemptKey, BuildKey},
    worker_attempt_details_fixtures::*,
    worker_recovery,
};
use reylo::sqlx::{self, SqlitePool};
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

pub async fn fixture() -> Fixture {
    let root = std::env::temp_dir().join(format!("sakti-recovery-{}", id()));
    std::fs::create_dir(&root).unwrap();
    let f = Fixture {
        app: worker_recovery::router(root.clone()),
        db: connect(&root.join("host.sqlite3")).await,
        root,
    };
    let db = &f.db;
    for ddl in [
        include_str!("../fixtures/schema/plan.sql"),
        "CREATE UNIQUE INDEX only_one_running ON plan_turns(status) WHERE status='running';",
        include_str!("../fixtures/schema/explorations.sql"),
        "DROP TABLE plan_turn_projects;",
        include_str!("../fixtures/schema/agents.sql"),
        include_str!("../fixtures/schema/missions.sql"),
        include_str!("../fixtures/schema/delivery-gate.sql"),
        include_str!("../fixtures/schema/specify.sql"),
        include_str!("../fixtures/schema/build.sql"),
        include_str!("../fixtures/schema/work-slices.sql"),
        include_str!("../fixtures/schema/diffs.sql"),
        include_str!("../fixtures/schema/lifecycle.sql"),
        crate::worker_execution::SCHEMA,
        include_str!("../fixtures/schema/integration.sql"),
        crate::mission_verify::SCHEMA,
        include_str!("../fixtures/schema/merge.sql"),
        include_str!("../fixtures/schema/resumes.sql"),
        crate::worker_execution::restricted::SCHEMA,
        include_str!("../fixtures/schema/selection.sql"),
        "PRAGMA user_version=12;",
    ] {
        sqlx::raw_sql(ddl).execute(db).await.unwrap();
    }
    seed(db).await;
    graph(db, M, B).await;
    graph(db, N, OTHER).await;
    sqlx::query("INSERT INTO projects VALUES(?,'test','/repo','/repo/.git')")
        .bind(P)
        .execute(db)
        .await
        .unwrap();
    let project = json!({"project_id":P,"name":"test","base_branch":"refs/heads/main",
        "base_commit":"a".repeat(40)});
    sqlx::query("UPDATE mission_members SET project_json=?")
        .bind(project.to_string())
        .execute(db)
        .await
        .unwrap();
    let location = json!({"root":"/repo","common":"/repo/.git","root_id":"1:2","common_id":"1:3"});
    sqlx::query("UPDATE build_members SET location=?")
        .bind(location.to_string())
        .execute(db)
        .await
        .unwrap();
    let content = json!({"markdown":SECRET,"projects":[]});
    let spec = json!({"mission_id":M,"revision":1,"origin":"user",
        "source_turn_id":null,"content":content});
    sqlx::query("UPDATE build_authorizations SET specification=? WHERE build_id=?")
        .bind(spec.to_string())
        .bind(B)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO specify_revisions VALUES(?,1,'user',NULL,?)")
        .bind(M)
        .bind(content.to_string())
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO specify_approvals VALUES(?,1)")
        .bind(M)
        .execute(db)
        .await
        .unwrap();
    // Override only the Worker; the Leader must still use the approved PI profile.
    let declared = json!({"agent_id":"codex","model":null,"options":{}});
    let graph = json!({"slices":[
        {"id":"desktop","title":"Desktop","objective":SECRET,"project_id":P,"depends_on":[]},
        {"id":"api","title":"API check","objective":SECRET,"project_id":P,
         "depends_on":["desktop"],"worker":declared}
    ]});
    sqlx::query("DELETE FROM slice_generations WHERE build_id=?")
        .bind(B)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO slice_generations VALUES(?,?,'ready',NULL,?)")
        .bind(B)
        .bind(id())
        .bind(graph.to_string())
        .execute(db)
        .await
        .unwrap();
    let dependency = id();
    reserve(db, "desktop", &dependency, None).await;
    worker(db, B, "desktop", &dependency, "completed", None).await;
    bind(db, "desktop", &dependency).await;
    sqlx::query("INSERT INTO lifecycle_completed_attempts VALUES(?,?)")
        .bind(&dependency)
        .bind("a".repeat(40))
        .execute(db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lifecycle_integrations VALUES(?,'desktop',?,?,?,?)")
        .bind(B)
        .bind(P)
        .bind(&dependency)
        .bind("a".repeat(40))
        .bind("a".repeat(40))
        .execute(db)
        .await
        .unwrap();
    reserve(db, "api", A, None).await;
    sqlx::query(
        "INSERT INTO lifecycle_worker_attempts
         SELECT attempt_id,build_id,slice_id,project_id,base_commit,branch,path,directory_id,
                'failed',3,'ask_for_approval','protocol_error' FROM slice_attempts WHERE attempt_id=?",
    )
    .bind(A)
    .execute(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO worker_control(attempt_id,selection_json,safe) VALUES(?,?,0)")
        .bind(A)
        .bind(json!({"profile_id":null,"configuration":declared}).to_string())
        .execute(db)
        .await
        .unwrap();
    bind(db, "api", A).await;
    let op = run(db, A, 2, Some("protocol_error")).await;
    sqlx::query(
        "UPDATE worker_runs SET dispatch='dispatched',process_group=321,output='check failed'
         WHERE operation_id=?",
    )
    .bind(op)
    .execute(db)
    .await
    .unwrap();
    worker(db, B, "api", F, "failed", Some("protocol_error")).await;
    run(db, F, 2, Some("protocol_error")).await; // historical, private sentinel output
    sqlx::raw_sql(include_str!("../fixtures/schema/recovery.sql"))
        .execute(db)
        .await
        .unwrap();
    f
}

pub async fn retry(db: &SqlitePool) {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::raw_sql(
        "DELETE FROM lifecycle_current_workers WHERE slice_id='api';
         DELETE FROM slice_attempts WHERE slice_id='api';",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO slice_attempts VALUES(?,?,?,?,?,?,?,'dir','prepared',NULL)")
        .bind(B)
        .bind("api")
        .bind(P)
        .bind(R)
        .bind("a".repeat(40))
        .bind(format!("sakti/w/{M}/{R}"))
        .bind(format!("/{SECRET}/{R}"))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO lifecycle_worker_attempts VALUES(?,?,?,?,?,?,?,'dir','prepared',1,'ask_for_approval',NULL)",
    )
    .bind(R)
    .bind(B)
    .bind("api")
    .bind(P)
    .bind("a".repeat(40))
    .bind(format!("sakti/w/{M}/{R}"))
    .bind(format!("/{SECRET}/{R}"))
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO worker_control(attempt_id,selection_json) VALUES(?,?)")
        .bind(R)
        .bind(SELECTED)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT OR REPLACE INTO lifecycle_current_workers VALUES(?,?,?,?)")
        .bind(B)
        .bind("api")
        .bind(P)
        .bind(R)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

pub async fn count(db: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM worker_recovery_notices")
        .fetch_one(db)
        .await
        .unwrap()
}

pub async fn state(db: &SqlitePool) -> String {
    sqlx::query_scalar("SELECT state FROM worker_recovery_notices WHERE attempt_id=?")
        .bind(A)
        .fetch_one(db)
        .await
        .unwrap()
}

pub async fn wait_state(db: &SqlitePool, target: &str) {
    timeout(DEADLINE, async {
        while count(db).await == 0 || state(db).await != target {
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
        let bind = move |_: &RunRequest,
                         _: String,
                         capture: crate::harnesses::toolkits::Submitted|
              -> RunPort {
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
