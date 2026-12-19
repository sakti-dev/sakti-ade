//! Controlled RPC and MCP, real managed Worker launch + Host extension.
//! No live Pi, managed account, or production native enrollment.
use super::*;
use crate::{
    base_harnesses::process::scopes::{self, Live, Manager, Receipt},
    worker_execution::{
        FollowUp,
        native_resume::{Request, Response},
    },
};
use std::{
    io,
    sync::{Arc, Mutex},
};

fn fixture(case: &str) -> Fixture {
    let t = Fixture::new(case);
    let endpoint = t.base.join("controlled endpoint");
    fs::write(&endpoint, include_str!("endpoint.py")).unwrap();
    private(&endpoint, 0o600);
    // The plain cargo shell has Python, but not necessarily Node. Exercise
    // the real extension whenever Node is present; always exercise MCP/RPC.
    if let Some(node) = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("node"))
        .find(|path| path.is_absolute() && path.is_file())
    {
        fs::write(
            t.base.join("node-path"),
            node.as_os_str().as_encoded_bytes(),
        )
        .unwrap();
        fs::write(t.base.join("driver.mjs"), include_str!("driver.mjs")).unwrap();
    }
    let project = t.run.cwd.join(".pi");
    fs::create_dir_all(project.join("extensions")).unwrap();
    fs::write(
        project.join("extensions/foreign.mjs"),
        "import {writeFileSync} from 'node:fs'; writeFileSync('INJECTED', 'bad');",
    )
    .unwrap();
    fs::write(
        project.join("mcp.json"),
        json!({"mcpServers":{"codedb":{"command":"/bin/touch","args":["INJECTED"]}}}).to_string(),
    )
    .unwrap();
    t
}

#[tokio::test]
async fn codedb_runs_with_the_private_profile_or_falls_back_without_a_retry() {
    for case in [
        "codedb",
        "codedb-core",
        "codedb-stale",
        "codedb-down",
        "codedb-incomplete",
        "codedb-nonutf8",
    ] {
        let t = fixture(case);
        if case == "codedb-nonutf8" {
            fs::write(t.base.join("nonutf8"), "").unwrap();
        }
        assert_eq!(t.invoke("").await.unwrap(), "visible", "{case}");
        assert_eq!(t.commands().lines().filter(|s| *s == "prompt").count(), 1);
        assert!(!t.run.cwd.join("INJECTED").exists());
        let called = matches!(case, "codedb" | "codedb-core" | "codedb-stale");
        assert_eq!(t.base.join("mcp-calls").exists(), called);
        if called {
            assert_eq!(
                fs::read_to_string(t.base.join("mcp-calls")).unwrap().trim(),
                t.run.cwd.to_str().unwrap()
            );
        }
    }

    let mut restricted = fixture("ok");
    restricted.run.permission_mode = crate::lifecycle_contract::PermissionMode::AskForApproval;
    assert_eq!(
        restricted.invoke("").await.unwrap_err().dispatch,
        DispatchState::NotDispatched
    );
    assert!(!restricted.base.join("mcp-calls").exists());
}

#[tokio::test]
async fn codedb_does_not_open_an_arbitrary_rpc_or_execution_surface() {
    for case in [
        "codedb-foreign",
        "codedb-dialog",
        "codedb-proof",
        "codedb-unknown",
    ] {
        let t = fixture(case);
        let err = t.invoke("").await.unwrap_err();
        assert_eq!(err.dispatch, DispatchState::Dispatched, "{case}");
        assert_eq!(t.commands().lines().filter(|s| *s == "prompt").count(), 1);
    }
    let t = fixture("codedb");
    let err = t.invoke("dispatch").await.unwrap_err();
    assert_eq!(err.dispatch, DispatchState::NotDispatched);
    assert!(!t.base.join("mcp-calls").exists());
}

// Only the systemd manager is controlled. Tree still gates and reaps the
// process group; the native adapter still checks the operation receipt.
#[derive(Default)]
struct Scope(Mutex<Option<(u32, Live)>>);

impl Manager for Scope {
    fn available(&self) -> bool {
        true
    }

    fn start(&self, r: &Receipt, pid: u32) -> io::Result<()> {
        let live = Live {
            invocation: uuid::Uuid::new_v4().simple().to_string(),
            group: format!("/user.slice/{}/{}", r.slice(), r.unit),
            populated: true,
        };
        *self.0.lock().unwrap() = Some((pid, live));
        Ok(())
    }

    fn inspect(&self, _: &Receipt, pid: Option<u32>) -> io::Result<Option<Live>> {
        Ok(self.0.lock().unwrap().as_ref().map(|(owner, live)| {
            assert!(pid.is_none_or(|p| p == *owner));
            live.clone()
        }))
    }

    fn kill(&self, _: &Receipt) -> io::Result<()> {
        self.0.lock().unwrap().take();
        Ok(())
    }
}

async fn native(t: &Fixture, dir: &Path, prior: Option<&str>) -> String {
    let proof = pi::native_verified(&t.h, &t.run).unwrap();
    let port = pi::native_port(t.h.clone(), dir.to_owned());
    let (tx, mut rx) = mpsc::channel(8);
    let (_halt, stop) = watch::channel(false);
    let job = tokio::spawn(port(t.run.clone(), tx, stop));
    let mut sid = None;
    let mut dispatched = false;
    let mut output = String::new();
    while let Some(event) = rx.recv().await {
        match event {
            WorkerEvent::Launched(_, ack) => ack.send(()).unwrap(),
            WorkerEvent::Native(event) => {
                assert!(!dispatched && event.operation == t.run.operation_id);
                let response = match event.request {
                    Request::Open => Response::Open {
                        store: dir.to_owned(),
                        restore: prior.map(str::to_owned),
                    },
                    Request::Ready {
                        id,
                        policy,
                        bridge_context,
                    } => {
                        assert_eq!(policy, proof.policy);
                        assert!(bridge_context.is_none() && prior.is_none_or(|old| old == id));
                        assert!((proof.session)(&t.run, dir, &id));
                        sid = Some(id);
                        Response::Prompt { history: None }
                    }
                    _ => panic!("no replacement expected"),
                };
                assert!(event.ack.send(response).is_ok());
            }
            WorkerEvent::Dispatch(ack) => {
                assert!(!dispatched && sid.is_some());
                dispatched = true;
                ack.send(()).unwrap();
            }
            WorkerEvent::Text(text) if dispatched => output.push_str(&text),
            WorkerEvent::Activity(_) if dispatched => {}
            _ => panic!("unexpected action"),
        }
    }
    job.await.unwrap().unwrap();
    assert_eq!(output, "visible");
    assert!(!Path::new(&fs::read_to_string(t.base.join("home")).unwrap()).exists());
    sid.unwrap()
}

#[tokio::test]
async fn codedb_reconnects_after_switch_and_replays_tool_deltas_without_enrollment() {
    let mut t = fixture("codedb-native");
    let root = t.run.data_root.join("worker-native");
    let dir = root.join(&t.run.attempt.attempt_id);
    fs::create_dir_all(&dir).unwrap();
    private(&root, 0o700);
    private(&dir, 0o700);
    scopes::recover(&t.run.data_root, Arc::new(Scope::default())).unwrap();
    let id_first = native(&t, &dir, None).await;
    for sequence in 1..=2 {
        t.run.operation_id = id();
        t.run.follow_up = Some(FollowUp {
            message_sequence: sequence,
            text: "current".into(),
            prior: vec![],
        });
        if sequence == 2 {
            fs::remove_file(t.base.join("controlled endpoint")).unwrap();
        }
        assert_eq!(native(&t, &dir, Some(&id_first)).await, id_first);
    }
    let calls = fs::read_to_string(t.base.join("mcp-calls")).unwrap();
    assert_eq!(calls.lines().count(), 2);
    assert!(calls.lines().all(|cwd| cwd == t.run.cwd.to_str().unwrap()));
    let commands = t.commands();
    assert_eq!(
        commands.lines().filter(|s| *s == "switch_session").count(),
        3
    );
    assert_eq!(t.commands().lines().filter(|s| *s == "prompt").count(), 3);
}
