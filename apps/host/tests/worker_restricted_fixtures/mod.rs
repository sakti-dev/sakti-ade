use crate::{
    worker_execution::{Service, WorkerEvent, WorkerPort, restricted},
    worker_execution_fixtures::{Case, Http},
};
use reylo::sqlx;
use sakti_runtime_contract::{DispatchState, RunErrorCode, RunFailure};
use std::sync::Arc;
use tokio::{
    process::Command,
    sync::{mpsc, oneshot},
};

pub async fn setup(names: &[&str]) -> Case {
    let f = Case::for_bridge(names).await;
    let db = f.db().await;
    sqlx::query(
        "UPDATE mission_approvals SET selection_json=json_set(
         selection_json,'$.configuration.agent_id','pi')",
    )
    .execute(&db)
    .await
    .unwrap();
    f
}

pub async fn service(f: &Case, case: &'static str) -> (Service, mpsc::Receiver<String>) {
    let result = v11(f, case).await;
    let db = f.db().await;
    sqlx::raw_sql(include_str!("../fixtures/schema/selection.sql"))
        .execute(&db)
        .await
        .unwrap();
    result
}

pub async fn v11(f: &Case, case: &'static str) -> (Service, mpsc::Receiver<String>) {
    let (result, rx) = mpsc::channel(8);
    // Exercise the historical v11 HTTP/SQLite contract, not a provider hook.
    let port: WorkerPort = Arc::new(move |run, events, mut stop| {
        let result = result.clone();
        Box::pin(async move {
            let error = || RunFailure {
                code: RunErrorCode::Protocol,
                dispatch: DispatchState::Dispatched,
            };
            if run.attempt.slice_id != "api" {
                let _ = stop.wait_for(|s| *s).await;
                return Ok(());
            }
            let mut child = Command::new("sleep")
                .arg("60")
                .process_group(0)
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let routine = async {
                for pid in [child.id(), None] {
                    let (ack, rx) = oneshot::channel();
                    let event = match pid {
                        Some(id) => WorkerEvent::Launched(id, ack),
                        None => WorkerEvent::Dispatch(ack),
                    };
                    events.send(event).await.map_err(|_| error())?;
                    rx.await.map_err(|_| error())?;
                }
                for i in 0..(if case == "two" { 2 } else { 1 }) {
                    let mut proof = crate::worker_runtime_contract::PermissionProof {
                        attempt_id: run.attempt.attempt_id.clone(),
                        permission_id: uuid::Uuid::new_v4().to_string(),
                        action_sha256: format!("{:064x}", i + 1),
                        context_sha256:
                            crate::worker_execution::native_resume::evidence::bridge_context(&run)
                                .unwrap(),
                    };
                    match case {
                        "bad-id" => proof.permission_id = "invalid".into(),
                        "bad-hash" => proof.action_sha256 = "bad".into(),
                        "bad-context" => proof.context_sha256 = "f".repeat(64),
                        _ => {}
                    }
                    let (ack, rx) = oneshot::channel();
                    events
                        .send(WorkerEvent::RequestAction {
                            proof: proof.clone(),
                            summary: "Historical action".into(),
                            ack,
                        })
                        .await
                        .map_err(|_| error())?;
                    if !rx.await.map_err(|_| error())? {
                        return Err(error());
                    }
                    let (ack, rx) = oneshot::channel();
                    events
                        .send(WorkerEvent::AuthorizeAction { proof, ack })
                        .await
                        .map_err(|_| error())?;
                    let allowed = rx.await.map_err(|_| error())?;
                    result
                        .send(if allowed { "allow" } else { "deny" }.into())
                        .await
                        .unwrap();
                }
                if case == "loss" { Err(error()) } else { Ok(()) }
            };
            let outcome =
                tokio::select! { biased; _=stop.wait_for(|s|*s)=>Err(error()), v=routine=>v};
            let _ = child.kill().await;
            let _ = child.wait().await;
            outcome
        })
    });
    let s = f.service(port).await;
    let db = f.db().await;
    sqlx::raw_sql(restricted::SCHEMA)
        .execute(&db)
        .await
        .unwrap();
    (s, rx)
}

pub async fn pending(http: &Http) -> String {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let list = http.get().await;
            let worker = &list["workers"][0];
            if let Some(id) = worker["pending_permission"]["permission_id"].as_str() {
                assert_eq!(worker["state"], "waiting_permission");
                assert!(!list.to_string().contains("SAKTI_PI"));
                return id.to_owned();
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap()
}
