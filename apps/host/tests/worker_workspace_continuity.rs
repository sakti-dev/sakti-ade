//! Standalone lifecycle pump. Only the external runtime and adjacent receipt owner are faked.
#![allow(dead_code, unused_imports)]
#[path = "../src/agents/mod.rs"]
mod agents;
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[path = "../src/harnesses/mod.rs"]
mod harnesses;
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
mod mission_diff_fixtures;
#[path = "../src/missions/diffs/mod.rs"]
mod mission_diffs;
#[path = "../src/plan/mod.rs"]
mod plan;
#[path = "../src/projects/mod.rs"]
mod projects;
#[path = "../src/missions/work_slices/mod.rs"]
mod work_slices;
#[path = "../src/workers/execution/mod.rs"]
mod worker_execution;
mod worker_execution_fixtures;
#[allow(dead_code, reason = "Shared by Worker adapter tests")]
#[path = "../src/workers/contract/mod.rs"]
mod worker_runtime_contract;

#[allow(dead_code, reason = "Standalone tests mount selected Host modules")]
#[path = "../src/db/shared.rs"]
mod db;
use harnesses::catalog;
use mission_diff_fixtures::{BUILD, MISSION, PROJECT, git};
use reylo::sqlx;
use serde_json::{Value, json};
use std::{fs, sync::Arc, time::Duration};
use tokio::sync::watch;
use worker_execution::{WorkerEvent, WorkerPort};
use worker_execution_fixtures::*;

use db::plan::RecoveryTarget;
use tokio::sync::{mpsc, oneshot};
use worker_execution::{WorkerRun, workspace};

async fn schema(f: &Case) {
    let c = f.db().await;
    sqlx::raw_sql(include_str!("fixtures/schema/project-onboarding.sql"))
        .execute(&c)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("fixtures/schema/workspace-recovery.sql"))
        .execute(&c)
        .await
        .unwrap();
    let mut tx = c.begin().await.unwrap();
    sqlx::raw_sql(include_str!("fixtures/schema/worker-workspace.sql"))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("fixtures/schema/worker-workspace.sql"))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

fn peer() -> (
    WorkerPort,
    mpsc::UnboundedReceiver<(WorkerRun, oneshot::Sender<()>)>,
) {
    let (send, rx) = mpsc::unbounded_channel();
    let port: WorkerPort = Arc::new(move |run, events, mut cancel| {
        let send = send.clone();
        Box::pin(async move {
            let (mark, ack) = oneshot::channel();
            events
                .send(WorkerEvent::Launched(12345, mark))
                .await
                .unwrap();
            ack.await.unwrap();
            let (mark, ack) = oneshot::channel();
            events.send(WorkerEvent::Dispatch(mark)).await.unwrap();
            ack.await.unwrap();
            events
                .send(WorkerEvent::Text("one fresh answer".into()))
                .await
                .unwrap();
            let (release, done) = oneshot::channel();
            assert!(send.send((run, release)).is_ok());
            tokio::select! {_ = done=>Ok(()), _ = cancel.wait_for(|v|*v)=> Err(sakti_runtime_contract::RunFailure{
            code:sakti_runtime_contract::RunErrorCode::Cancelled,dispatch:sakti_runtime_contract::DispatchState::Dispatched})}
        })
    });
    (port, rx)
}

async fn request(f: &Case, rows: &[&Value]) -> (String, Vec<RecoveryTarget>) {
    let targets = rows
        .iter()
        .map(|v| RecoveryTarget {
            scope: "worker".into(),
            mission_id: v["mission_id"].as_str().unwrap().into(),
            attempt_id: v["attempt_id"].as_str().unwrap().into(),
        })
        .collect::<Vec<_>>();
    let r = id();
    let db = f.db().await;
    sqlx::query("INSERT INTO workspace_recovery_requests VALUES(?,?)")
        .bind(&r)
        .bind(serde_json::to_string(&targets).unwrap())
        .execute(&db)
        .await
        .unwrap();
    (r, targets)
}
async fn reboot_gate(f: &Case) {
    let db = f.db().await;
    sqlx::query(
        "UPDATE lifecycle_state SET resume_required=1,version=version+1 WHERE resume_required=0",
    )
    .execute(&db)
    .await
    .unwrap();
}

#[tokio::test]
async fn pi_worker_checkpoint_requires_the_exact_private_session_and_policy() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use worker_execution::native_resume::evidence;

    let f = Case::new(&["api"]).await;
    let attempt = f.reserve("api").await;
    let (port, mut seen) = peer();
    let svc = f.service(port).await;
    let pump = start(&svc);
    let (mut run, release) = tokio::time::timeout(Duration::from_secs(10), seen.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(run.attempt.attempt_id, attempt);
    run.permission_mode = lifecycle_contract::PermissionMode::FullAccess;
    run.selection.configuration.agent_id = "pi".into();
    run.selection.configuration.model = Some("fixture/a".into());
    run.selection.configuration.options = [("thought_level".into(), "low".into())].into();
    assert!(evidence::pi_codemode_policy(&run, "fixture/a", "low").is_some());
    assert!(evidence::pi_codemode_policy(&run, "fixture/a", "high").is_none());

    let store = run.data_root.join("worker-native").join(&attempt);
    let cwd = store.join("cwd");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&cwd)
        .unwrap();
    let session = id();
    assert!(evidence::pi_codemode_missing(&run, &store, &session));
    let path = store.join("session");
    let transcript = format!(
        "{}\n{}\n{}\n",
        json!({"type":"session","version":3,"id":session,"cwd":cwd,"timestamp":"2026-01-01T00:00:00Z"}),
        json!({"type":"message","id":"system","parentId":null,"message":{"role":"system","content":"Managed Worker instructions"}}),
        json!({"type":"message","id":"turn","parentId":"system","message":{"role":"user","content":"Work on the assigned slice."}})
    );
    fs::write(&path, &transcript).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(evidence::pi_codemode_session(&run, &store, &session));
    assert!(!evidence::pi_codemode_session(&run, &store, &id()));
    assert!(!evidence::pi_codemode_missing(&run, &store, &session));
    assert_eq!(
        evidence::pi_codemode_results(&run, &store, &session),
        Some(0)
    );
    let call = json!({"type":"message","id":"call","parentId":"turn","message":{
        "role":"assistant","content":[{"type":"toolCall","name":"sakti_codemode","id":"script"}]
    }});
    let with_call = format!("{transcript}{call}\n");
    fs::write(&path, &with_call).unwrap();
    assert_eq!(evidence::pi_codemode_results(&run, &store, &session), None);
    let result = json!({"type":"message","id":"result","parentId":"call","message":{
        "role":"toolResult","toolName":"sakti_codemode","toolCallId":"script","isError":false
    }});
    fs::write(&path, format!("{with_call}{result}\n")).unwrap();
    assert_eq!(
        evidence::pi_codemode_results(&run, &store, &session),
        Some(1)
    );
    fs::write(&path, transcript.trim_end()).unwrap();
    assert!(!evidence::pi_codemode_session(&run, &store, &session));
    release.send(()).unwrap();
    stop(pump).await;
}

#[tokio::test]
async fn codex_worker_rollout_requires_a_result_for_each_namespaced_call() {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    use worker_execution::native_resume::evidence;

    let f = Case::new(&["api"]).await;
    let attempt = f.reserve("api").await;
    let (port, mut seen) = peer();
    let svc = f.service(port).await;
    let pump = start(&svc);
    let (run, release) = tokio::time::timeout(Duration::from_secs(10), seen.recv())
        .await
        .unwrap()
        .unwrap();
    let store = run.data_root.join("worker-native").join(attempt);
    let cwd = store.join("cwd");
    let day = store.join("sessions/2026/12/21");
    for path in [&cwd, &day] {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .unwrap();
    }
    let session = id();
    let path = day.join(format!("rollout-2026-12-21T00-00-00-{session}.jsonl"));
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    let rows = [
        json!({"type":"session_meta","payload":{"id":session,"cwd":cwd,"model_provider":"openai"}}),
        json!({"type":"response_item","payload":{"type":"message","role":"user"}}),
        json!({"type":"response_item","payload":{"type":"additional_tools","role":"developer","tools":[]}}),
        json!({"type":"response_item","payload":{"type":"function_call","namespace":"mcp__sakti","name":"sakti_codemode","call_id":"call_1"}}),
        json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"call_1"}}),
    ];
    let write = |records: &[Value]| {
        let transcript: String = records.iter().map(|row| format!("{row}\n")).collect();
        fs::write(&path, transcript).unwrap();
    };
    write(&rows[..4]);
    assert_eq!(
        evidence::codex_codemode_results(&run, &store, &session),
        None
    );
    write(&rows);
    assert_eq!(
        evidence::codex_codemode_results(&run, &store, &session),
        Some(1)
    );
    assert!(!evidence::codex_codemode_session(&run, &store, &id()));
    release.send(()).unwrap();
    stop(pump).await;
}

#[tokio::test]
async fn a_reaped_pi_timeout_resumes_the_same_session_only_once() {
    use lifecycle_contract::PermissionMode;
    use sakti_runtime_contract::{DispatchState, RunErrorCode, RunFailure};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use worker_execution::native_resume::{
        Gate, Negotiation, Registration, Request, Response, Verified, evidence,
    };

    let f = Case::assigned(
        &["api"],
        &[(
            "api",
            json!({"agent_id":"pi","model":"fixture/a","options":{"thought_level":"low"}}),
        )],
        true,
    )
    .await;
    let attempt = f.reserve("api").await;
    let fallback: WorkerPort = Arc::new(|_, _, _| panic!("native Worker fell back"));
    let mut svc = f.service(fallback.clone()).await;
    schema(&f).await;
    let mut c = f.conn().await;
    for migration in [
        include_str!("fixtures/schema/permissions.sql"),
        include_str!("fixtures/schema/selection.sql"),
        include_str!("fixtures/schema/chat.sql"),
        include_str!("fixtures/schema/native-resume.sql"),
        worker_execution::native_resume::TIMEOUT_SCHEMA,
        include_str!("fixtures/schema/worker-activity.sql"),
    ] {
        sqlx::raw_sql(migration).execute(&mut c).await.unwrap();
    }
    db::codemode::install_sqlx(&mut c).await.unwrap();
    svc.resume(mission_diff_fixtures::MISSION, &id())
        .await
        .unwrap();
    sqlx::query("INSERT OR REPLACE INTO worker_modes VALUES(?,'full_access')")
        .bind(mission_diff_fixtures::BUILD)
        .execute(&mut c)
        .await
        .unwrap();
    drop(c);
    f.release_gate().await;

    let (calls, mut seen) = mpsc::unbounded_channel();
    let mut gate = Gate::with_registration(
        harnesses::open(&f.data).unwrap(),
        Registration {
            agent: "pi",
            mode: PermissionMode::FullAccess,
            verified: |_, run| {
                Some(Verified {
                    install: [7; 32],
                    policy: evidence::pi_codemode_policy(run, "fixture/a", "low")?,
                    requires_principal: false,
                    first_session_pending: false,
                    session: evidence::pi_codemode_session,
                    missing: evidence::pi_codemode_missing,
                })
            },
            port: Arc::new(move |_, store| {
                let calls = calls.clone();
                Arc::new(move |run, events, _| {
                    let (store, calls) = (store.clone(), calls.clone());
                    Box::pin(async move {
                        let (ack, reply) = oneshot::channel();
                        events
                            .send(WorkerEvent::Launched(12345, ack))
                            .await
                            .unwrap();
                        reply.await.unwrap();
                        let ask = |request| async {
                            let (ack, reply) = oneshot::channel();
                            events
                                .send(WorkerEvent::Native(Negotiation {
                                    operation: run.operation_id.clone(),
                                    request,
                                    ack,
                                }))
                                .await
                                .unwrap();
                            reply.await.unwrap()
                        };
                        let Response::Open {
                            store: admitted,
                            restore,
                        } = ask(Request::Open).await
                        else {
                            panic!("expected a session store");
                        };
                        assert_eq!(store, admitted);
                        let path = store.join("session");
                        let session = if let Some(session) = &restore {
                            session.clone()
                        } else {
                            let cwd = store.join("cwd");
                            fs::DirBuilder::new().mode(0o700).create(&cwd).unwrap();
                            let session = id();
                            fs::write(&path, format!("{}\n{}\n",
                            json!({"type":"session","version":3,"id":session,"cwd":cwd,"timestamp":"2026-01-01T00:00:00Z"}),
                            json!({"type":"message","id":"turn","parentId":null,"message":{"role":"user","content":"Build the slice."}})
                        )).unwrap();
                            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
                            session
                        };
                        let ready = ask(Request::Ready {
                            id: session.clone(),
                            policy: evidence::pi_codemode_policy(&run, "fixture/a", "low").unwrap(),
                            bridge_context: None,
                        })
                        .await;
                        assert!(matches!(
                            (restore.as_ref(), ready),
                            (None, Response::Prompt { history: None })
                                | (Some(_), Response::Recover { .. })
                        ));
                        let (ack, reply) = oneshot::channel();
                        events.send(WorkerEvent::Dispatch(ack)).await.unwrap();
                        reply.await.unwrap();
                        calls.send((session, restore.is_some())).unwrap();
                        if restore.is_some() {
                            fs::write(run.cwd.join("tracked"), "finished after resume").unwrap();
                            git(&run.cwd, &["commit", "-qam", "complete resumed slice"]);
                        } else {
                            fs::write(run.cwd.join("tracked"), "saved before timeout").unwrap();
                            git(&run.cwd, &["commit", "-qam", "record completed edit"]);
                            let mut conn = db::connect_sqlite(
                                &run.data_root.join("host.sqlite3"),
                                db::Policy::Worker,
                            )
                            .await
                            .unwrap();
                            sqlx::query(
                                "INSERT INTO codemode_runs(script_id,scope,conversation_id,turn_id,ordinal,
                                 code,line_count,status,started_ms,ended_ms) VALUES(?,'worker',?,?,1,'edit',1,'completed',0,1)",
                            )
                            .bind(id())
                            .bind(&run.attempt.attempt_id)
                            .bind(&run.operation_id)
                            .execute(&mut conn)
                            .await
                            .unwrap();
                            sqlx::query("INSERT INTO worker_activity_runs VALUES(?,0,NULL)")
                                .bind(&run.operation_id)
                                .execute(&mut conn)
                                .await
                                .unwrap();
                            sqlx::query(
                                "INSERT INTO worker_activity_tools VALUES(?,1,'write','tracked','completed')",
                            )
                            .bind(&run.operation_id)
                            .execute(&mut conn)
                            .await
                            .unwrap();
                            let transcript = fs::read_to_string(&path).unwrap();
                            let call = json!({"type":"message","id":"call","parentId":"turn","message":{
                                "role":"assistant","content":[{"type":"toolCall","name":"sakti_codemode","id":"script"}]
                            }});
                            let result = json!({"type":"message","id":"result","parentId":"call","message":{
                                "role":"toolResult","toolName":"sakti_codemode","toolCallId":"script","isError":false
                            }});
                            fs::write(path, format!("{transcript}{call}\n{result}\n")).unwrap();
                        }
                        fs::write(
                            run.data_root.join(format!("reaped-{}", run.operation_id)),
                            "",
                        )
                        .unwrap();
                        if restore.is_some() {
                            Ok(())
                        } else {
                            Err(RunFailure {
                                code: RunErrorCode::Timeout,
                                dispatch: DispatchState::Dispatched,
                            })
                        }
                    })
                })
            }),
        },
    );
    gate.scope = |root, operation| Ok(Some(root.join(format!("reaped-{operation}")).is_file()));
    svc.enable_native_workers(gate.clone());
    let pump = start(&svc);
    let observed = tokio::time::timeout(Duration::from_secs(6), async {
        while f.count("worker_native_timeout_recoveries").await == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    if observed.is_err() {
        let db = f.db().await;
        let state: (String, Option<String>) = sqlx::query_as(
            "SELECT state,error_code FROM lifecycle_worker_attempts WHERE attempt_id=?",
        )
        .bind(&attempt)
        .fetch_one(&db)
        .await
        .unwrap();
        panic!("fixture Worker failed to record a timeout: {state:?}");
    }
    let (session, restored) = seen.try_recv().unwrap();
    assert!(!restored);
    let rows = svc.list_workspace_recovery().await.unwrap();
    assert_eq!(rows[0]["state"], "resumable", "{rows:?}");
    stop(pump).await;
    drop(svc);
    let mut svc = f.service(fallback).await;
    svc.enable_native_workers(gate);
    let pump = start(&svc);
    assert_eq!(svc.list_workspace_recovery().await.unwrap(), rows);
    assert!(seen.try_recv().is_err());
    let (request_id, targets) = request(&f, &[&rows[0]]).await;
    let target = targets[0].clone();
    let result = svc
        .resume_workspace_recovery(request_id.clone(), target.clone())
        .await
        .unwrap();
    assert_eq!(result["outcome"], "resumed");
    let continued = tokio::time::timeout(Duration::from_secs(6), seen.recv()).await;
    if continued.is_err() {
        let db = f.db().await;
        let trace: Vec<(String, Option<String>)> =
            sqlx::query_as("SELECT dispatch,error_code FROM worker_runs ORDER BY generation")
                .fetch_all(&db)
                .await
                .unwrap();
        panic!("the continuation did not start: {trace:?}");
    }
    assert_eq!(continued.unwrap().unwrap(), (session, true));
    wait_async(|| async { f.count("worker_runs WHERE reaped=1").await == 2 }).await;
    assert_eq!(
        f.count("lifecycle_worker_attempts WHERE state='completed'")
            .await,
        1,
    );
    assert_eq!(
        svc.resume_workspace_recovery(request_id, target)
            .await
            .unwrap(),
        result
    );
    assert!(seen.try_recv().is_err());
    stop(pump).await;
}
#[tokio::test]
async fn exact_slice_has_one_successor_and_never_releases_its_sibling() {
    let f = Case::new(&["api", "desktop"]).await;
    f.reserve("api").await;
    f.reserve("desktop").await;
    let (port, mut seen) = peer();
    let svc = f.service(port.clone()).await;
    schema(&f).await;
    let db_file = f.data.join("host.sqlite3");
    let one = workspace::reserve_without_launch_sqlx(&db_file)
        .await
        .unwrap();
    let two = workspace::reserve_without_launch_sqlx(&db_file)
        .await
        .unwrap();
    assert_ne!(one.0, two.0);
    let http = f.http(&svc).await;
    assert_eq!(http.cmd(&two.0, "stop").await, 202);
    drop(http);
    drop(svc);
    reboot_gate(&f).await;
    let svc = f.service(port.clone()).await;
    let rows = svc.list_workspace_recovery().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["attempt_id"], one.1);
    assert_eq!(rows[0]["state"], "resumable");
    let db = f.db().await;
    let sibling_target: String = sqlx::query_scalar(
        "SELECT t.target FROM worker_workspace_targets t JOIN lifecycle_current_workers x USING(build_id,slice_id) WHERE x.attempt_id=?",
    )
    .bind(&two.0)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_ne!(rows[0]["mission_id"], sibling_target);
    let (r, ts) = request(&f, &[&rows[0]]).await;
    let t = ts[0].clone();
    let (a, b) = tokio::join!(
        svc.resume_workspace_recovery(r.clone(), t.clone()),
        svc.resume_workspace_recovery(r.clone(), t.clone())
    );
    let accepted = a.unwrap();
    assert_eq!(b.unwrap(), accepted);
    assert_eq!(accepted["outcome"], "resumed");
    let (r2, _) = request(&f, &[&rows[0]]).await;
    assert_eq!(
        svc.resume_workspace_recovery(r2, t.clone()).await.unwrap()["outcome"],
        "stale"
    );
    assert_eq!(f.count("worker_workspace_claims").await, 1);
    let pump = start(&svc);
    let (run, release) = tokio::time::timeout(Duration::from_secs(10), seen.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(run.attempt.attempt_id, one.0);
    assert_ne!(run.operation_id, one.1);
    assert_eq!(run.cwd, f.path(&one.0));
    fs::write(run.cwd.join("tracked"), "accepted result").unwrap();
    git(&run.cwd, &["commit", "-qam", "worker"]);
    release.send(()).unwrap();
    f.wait(&one.0, "completed").await;
    assert!(seen.try_recv().is_err());
    stop(pump).await;
    assert_eq!(
        svc.resume_workspace_recovery(r.clone(), t.clone())
            .await
            .unwrap(),
        accepted
    );
    drop(svc);
    let again = f.service(port).await;
    assert_eq!(
        again.resume_workspace_recovery(r, t).await.unwrap(),
        accepted
    );
    assert_eq!(f.count("worker_user_pauses").await, 1);
    assert_eq!(f.count("lifecycle_completed_attempts").await, 1);
    let resume_required: bool =
        sqlx::query_scalar("SELECT resume_required FROM lifecycle_state WHERE build_id=?")
            .bind(BUILD)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(resume_required);
}

#[tokio::test]
async fn ambiguous_partial_model_change_and_detached_target_cannot_dispatch() {
    let f = Case::new(&["api", "ui"]).await;
    f.reserve("api").await;
    f.reserve("ui").await;
    let (port, mut seen) = peer();
    let svc = f.service(port.clone()).await;
    schema(&f).await;
    let db_file = f.data.join("host.sqlite3");
    let a = workspace::reserve_without_launch_sqlx(&db_file)
        .await
        .unwrap();
    let b = workspace::reserve_without_launch_sqlx(&db_file)
        .await
        .unwrap();
    let c = f.db().await;
    sqlx::query(
        "UPDATE worker_runs SET dispatch='unknown',output='visible partial' WHERE operation_id=?",
    )
    .bind(&a.1)
    .execute(&c)
    .await
    .unwrap();
    sqlx::query("UPDATE worker_workspace_seals SET offered=1 WHERE operation_id=?")
        .bind(&a.1)
        .execute(&c)
        .await
        .unwrap();
    sqlx::query("UPDATE worker_operation_models SET selection=json_set(selection,'$.configuration.model','different') WHERE operation_id=?")
        .bind(&b.1)
        .execute(&c)
        .await
        .unwrap();
    drop(svc);
    reboot_gate(&f).await;
    let svc = f.service(port).await;
    let rows = svc.list_workspace_recovery().await.unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|row| row["state"] == "blocked" && row["reason"].is_string())
    );
    for row in &rows {
        let (r, ts) = request(&f, &[row]).await;
        assert_eq!(
            svc.resume_workspace_recovery(r, ts[0].clone())
                .await
                .unwrap()["outcome"],
            "blocked"
        );
    }
    let (r, ts) = request(&f, &[&rows[0]]).await;
    let mut wrong = ts[0].clone();
    wrong.attempt_id = rows[1]["attempt_id"].as_str().unwrap().into();
    assert!(svc.resume_workspace_recovery(r, wrong).await.is_err());
    assert_eq!(f.count("worker_workspace_claims").await, 0);
    let output: String = sqlx::query_scalar("SELECT output FROM worker_runs WHERE operation_id=?")
        .bind(&a.1)
        .fetch_one(&c)
        .await
        .unwrap();
    assert_eq!(output, "visible partial");
    assert!(seen.try_recv().is_err());
}

#[tokio::test]
async fn commit_to_launch_gap_keeps_receipt_and_never_requeues_automatically() {
    let f = Case::new(&["api"]).await;
    let attempt = f.reserve("api").await;
    let (port, mut seen) = peer();
    let first = f.service(port.clone()).await;
    schema(&f).await;
    let old = workspace::reserve_without_launch_sqlx(&f.data.join("host.sqlite3"))
        .await
        .unwrap();
    drop(first);
    reboot_gate(&f).await;
    let service = f.service(port.clone()).await;
    let rows = service.list_workspace_recovery().await.unwrap();
    let (id, targets) = request(&f, &[&rows[0]]).await;
    let target = targets[0].clone();
    let receipt = service
        .resume_workspace_recovery(id.clone(), target.clone())
        .await
        .unwrap();
    assert_eq!(receipt["outcome"], "resumed");
    // The pump has not received a chance to observe the in-memory job.
    drop(service);
    let again = f.service(port).await;
    assert_eq!(
        again.resume_workspace_recovery(id, target).await.unwrap(),
        receipt
    );
    let after = again.list_workspace_recovery().await.unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0]["mission_id"], rows[0]["mission_id"]);
    assert_ne!(after[0]["attempt_id"], old.1);
    assert_eq!(after[0]["state"], "blocked");
    let (new_id, targets) = request(&f, &[&after[0]]).await;
    assert_eq!(
        again
            .resume_workspace_recovery(new_id, targets[0].clone())
            .await
            .unwrap()["outcome"],
        "blocked"
    );
    assert_eq!(f.count("worker_workspace_claims").await, 1);
    assert_eq!(f.count("worker_runs").await, 2);
    assert_eq!(f.count("lifecycle_completed_attempts").await, 0);
    assert!(f.path(&attempt).is_dir());
    assert!(seen.try_recv().is_err());
}
