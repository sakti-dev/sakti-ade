use crate::{
    worker_execution::{
        Service, WorkerEvent, WorkerPort,
        restricted::{self, RestrictedPiPort},
    },
    worker_execution_fixtures::{Case, Http},
};
use sakti_runtime_contract::{DispatchState, RunErrorCode, RunFailure};
use std::{path::Path, process::Stdio, sync::Arc};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::{mpsc, oneshot},
};

pub fn setup(names: &[&str]) -> Case {
    let f = Case::for_bridge(names);
    f.db()
        .execute(
            "UPDATE mission_approvals SET selection_json=json_set(
             selection_json,'$.configuration.agent_id','pi')",
            [],
        )
        .unwrap();
    f
}

pub fn service(f: &Case, case: &'static str) -> (Service, mpsc::Receiver<String>) {
    let result = v11(f, case);
    f.db()
        .execute_batch(include_str!(
            "../../src/worker_execution/worker_selection_v12.sql"
        ))
        .unwrap();
    result
}

pub fn v11(f: &Case, case: &'static str) -> (Service, mpsc::Receiver<String>) {
    let (result, rx) = mpsc::channel(8);
    let restricted: RestrictedPiPort = Arc::new(move |run, events, mut stop, policy| {
        let result = result.clone();
        Box::pin(async move {
            assert_eq!(run.selection.configuration.agent_id, "pi");
            assert!(run.answer.is_none() && run.checkpoint.is_none());
            assert_eq!(
                std::fs::read_to_string(&policy.extension_path).unwrap(),
                restricted::pi::extension_source()
            );
            if run.attempt.slice_id != "api" {
                let _ = stop.wait_for(|s| *s).await;
                return Ok(());
            }
            let mut child = Command::new("python3")
                .arg(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("tests/worker_restricted_fixtures/peer.py"),
                )
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap())
                .env("SAKTI_PI_SOCKET", policy.socket_path)
                .env("SAKTI_PI_SECRET", policy.secret)
                .env("CASE", case)
                .current_dir(&run.cwd)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .process_group(0)
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let (tx, ack) = oneshot::channel();
            events
                .send(WorkerEvent::Launched(child.id().unwrap(), tx))
                .await
                .unwrap();
            ack.await.unwrap();
            let (tx, ack) = oneshot::channel();
            events.send(WorkerEvent::Dispatch(tx)).await.unwrap();
            ack.await.unwrap();
            drop(child.stdin.take());
            let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
            loop {
                tokio::select! {
                    _ = async { stop.wait_for(|v| *v).await.map(|_| ()) } => {
                        let _ = child.kill().await;
                        break;
                    }
                    line = lines.next_line() => match line.unwrap() {
                        Some(line) => result.send(line).await.unwrap(),
                        None => break,
                    }
                }
            }
            let status = child.wait().await.unwrap();
            if status.success() {
                Ok(())
            } else {
                Err(RunFailure {
                    code: RunErrorCode::Protocol,
                    dispatch: DispatchState::Dispatched,
                })
            }
        })
    });
    let full: WorkerPort = Arc::new(|_, _, _| panic!("restricted request escalated"));
    let s = f.service(restricted::wrap(full, restricted));
    f.db().execute_batch(restricted::SCHEMA).unwrap();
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
