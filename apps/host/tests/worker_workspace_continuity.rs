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

use builds::db;
use harnesses::catalog;
use mission_diff_fixtures::{BUILD, MISSION, PROJECT, git};
use rusqlite::params;
use serde_json::{Value, json};
use std::{fs, sync::Arc, time::Duration};
use tokio::sync::watch;
use worker_execution::{WorkerEvent, WorkerPort};
use worker_execution_fixtures::*;

use db::plan::RecoveryTarget;
use tokio::sync::{mpsc, oneshot};
use worker_execution::{WorkerRun, workspace};

fn schema(f: &Case) {
    let mut c = f.db();
    c.execute_batch(include_str!(
        "../sql/migrations/startup-project-onboarding.sql"
    ))
    .unwrap();
    c.execute_batch(include_str!(
        "../sql/migrations/startup-workspace-recovery.sql"
    ))
    .unwrap();
    let tx = c.transaction().unwrap();
    workspace::install(&tx).unwrap();
    workspace::install(&tx).unwrap();
    tx.commit().unwrap();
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

fn request(f: &Case, rows: &[&Value]) -> (String, Vec<RecoveryTarget>) {
    let targets = rows
        .iter()
        .map(|v| RecoveryTarget {
            scope: "worker".into(),
            mission_id: v["mission_id"].as_str().unwrap().into(),
            attempt_id: v["attempt_id"].as_str().unwrap().into(),
        })
        .collect::<Vec<_>>();
    let r = id();
    f.db()
        .execute(
            "INSERT INTO workspace_recovery_requests VALUES(?,?)",
            params![r, serde_json::to_string(&targets).unwrap()],
        )
        .unwrap();
    (r, targets)
}
fn reboot_gate(f: &Case) {
    f.db().execute("UPDATE lifecycle_state SET resume_required=1,version=version+1 WHERE resume_required=0",[]).unwrap();
}
#[tokio::test]
async fn exact_slice_has_one_successor_and_never_releases_its_sibling() {
    let f = Case::new(&["api", "desktop"]);
    f.reserve("api");
    f.reserve("desktop");
    let (port, mut seen) = peer();
    let svc = f.service(port.clone());
    schema(&f);
    let one = workspace::reserve_without_launch(&mut f.db()).unwrap();
    let two = workspace::reserve_without_launch(&mut f.db()).unwrap();
    assert_ne!(one.0, two.0);
    let http = f.http(&svc).await;
    assert_eq!(http.cmd(&two.0, "stop").await, 202);
    drop(http);
    drop(svc);
    reboot_gate(&f);
    let svc = f.service(port.clone());
    let rows = svc.list_workspace_recovery().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["attempt_id"], one.1);
    assert_eq!(rows[0]["state"], "resumable");
    let sibling_target:String=f.db().query_row("SELECT t.target FROM worker_workspace_targets t JOIN lifecycle_current_workers x USING(build_id,slice_id) WHERE x.attempt_id=?",[&two.0],|r|r.get(0)).unwrap();
    assert_ne!(rows[0]["mission_id"], sibling_target);
    let (r, ts) = request(&f, &[&rows[0]]);
    let t = ts[0].clone();
    let (a, b) = tokio::join!(
        svc.resume_workspace_recovery(r.clone(), t.clone()),
        svc.resume_workspace_recovery(r.clone(), t.clone())
    );
    let accepted = a.unwrap();
    assert_eq!(b.unwrap(), accepted);
    assert_eq!(accepted["outcome"], "resumed");
    let (r2, _) = request(&f, &[&rows[0]]);
    assert_eq!(
        svc.resume_workspace_recovery(r2, t.clone()).await.unwrap()["outcome"],
        "stale"
    );
    assert_eq!(f.count("worker_workspace_claims"), 1);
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
    let again = f.service(port);
    assert_eq!(
        again.resume_workspace_recovery(r, t).await.unwrap(),
        accepted
    );
    assert_eq!(f.count("worker_user_pauses"), 1);
    assert_eq!(f.count("lifecycle_completed_attempts"), 1);
    assert!(
        f.db()
            .query_row(
                "SELECT resume_required FROM lifecycle_state WHERE build_id=?",
                [BUILD],
                |row| row.get::<_, bool>(0)
            )
            .unwrap()
    );
}

#[tokio::test]
async fn ambiguous_partial_model_change_and_detached_target_cannot_dispatch() {
    let f = Case::new(&["api", "ui"]);
    f.reserve("api");
    f.reserve("ui");
    let (port, mut seen) = peer();
    let svc = f.service(port.clone());
    schema(&f);
    let a = workspace::reserve_without_launch(&mut f.db()).unwrap();
    let b = workspace::reserve_without_launch(&mut f.db()).unwrap();
    let c = f.db();
    c.execute(
        "UPDATE worker_runs SET dispatch='unknown',output='visible partial' WHERE operation_id=?",
        [&a.1],
    )
    .unwrap();
    c.execute(
        "UPDATE worker_workspace_seals SET offered=1 WHERE operation_id=?",
        [&a.1],
    )
    .unwrap();
    c.execute("UPDATE worker_operation_models SET selection=json_set(selection,'$.configuration.model','different') WHERE operation_id=?",[&b.1]).unwrap();
    drop(svc);
    reboot_gate(&f);
    let svc = f.service(port);
    let rows = svc.list_workspace_recovery().await.unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|row| row["state"] == "blocked" && row["reason"].is_string())
    );
    for row in &rows {
        let (r, ts) = request(&f, &[row]);
        assert_eq!(
            svc.resume_workspace_recovery(r, ts[0].clone())
                .await
                .unwrap()["outcome"],
            "blocked"
        );
    }
    let (r, ts) = request(&f, &[&rows[0]]);
    let mut wrong = ts[0].clone();
    wrong.attempt_id = rows[1]["attempt_id"].as_str().unwrap().into();
    assert!(svc.resume_workspace_recovery(r, wrong).await.is_err());
    assert_eq!(f.count("worker_workspace_claims"), 0);
    assert_eq!(
        f.db()
            .query_row(
                "SELECT output FROM worker_runs WHERE operation_id=?",
                [a.1],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        "visible partial"
    );
    assert!(seen.try_recv().is_err());
}

#[tokio::test]
async fn commit_to_launch_gap_keeps_receipt_and_never_requeues_automatically() {
    let f = Case::new(&["api"]);
    let attempt = f.reserve("api");
    let (port, mut seen) = peer();
    let first = f.service(port.clone());
    schema(&f);
    let old = workspace::reserve_without_launch(&mut f.db()).unwrap();
    drop(first);
    reboot_gate(&f);
    let service = f.service(port.clone());
    let rows = service.list_workspace_recovery().await.unwrap();
    let (id, targets) = request(&f, &[&rows[0]]);
    let target = targets[0].clone();
    let receipt = service
        .resume_workspace_recovery(id.clone(), target.clone())
        .await
        .unwrap();
    assert_eq!(receipt["outcome"], "resumed");
    // The pump has not received a chance to observe the in-memory job.
    drop(service);
    let again = f.service(port);
    assert_eq!(
        again.resume_workspace_recovery(id, target).await.unwrap(),
        receipt
    );
    let after = again.list_workspace_recovery().await.unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0]["mission_id"], rows[0]["mission_id"]);
    assert_ne!(after[0]["attempt_id"], old.1);
    assert_eq!(after[0]["state"], "blocked");
    let (new_id, targets) = request(&f, &[&after[0]]);
    assert_eq!(
        again
            .resume_workspace_recovery(new_id, targets[0].clone())
            .await
            .unwrap()["outcome"],
        "blocked"
    );
    assert_eq!(f.count("worker_workspace_claims"), 1);
    assert_eq!(f.count("worker_runs"), 2);
    assert_eq!(f.count("lifecycle_completed_attempts"), 0);
    assert!(f.path(&attempt).is_dir());
    assert!(seen.try_recv().is_err());
}
