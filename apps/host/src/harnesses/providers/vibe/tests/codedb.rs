//! Drive both real launchers with an isolated ACP peer, not a mock wire.
use super::{Case, Scope, candidates, case, exchange, fixture, id, scopes};
use crate::{
    harnesses::{self, worker_rpc::codedb_vibe},
    worker_execution::{WorkerEvent, managed_port},
};
use sakti_runtime_contract::{DispatchState, RunErrorCode, RunFailure};
use std::{fs, os::unix::fs::PermissionsExt, sync::Arc};
use tokio::sync::{mpsc, watch};

const AGENT: &str = "mistral-vibe";

fn setup() -> Case {
    let c = case(AGENT);
    let root = &c.run.data_root;
    scopes::recover(root, Arc::new(Scope::default())).unwrap();
    fixture::install_with_peer(root, AGENT, include_bytes!("fixtures/peer.py"));
    let bridge = root.join("test bridge");
    fs::write(&bridge, include_bytes!("fixtures/bridge.py")).unwrap();
    fs::set_permissions(&bridge, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(c.run.cwd.join("sentinel"), id()).unwrap();
    c
}

async fn production(c: &Case, scenario: &str) -> Result<(), RunFailure> {
    let root = &c.run.data_root;
    fs::write(root.join("scenario"), scenario).unwrap();
    let h = harnesses::open(root).unwrap();
    let (events, mut rx) = mpsc::channel(8);
    let (_stop, signal) = watch::channel(false);
    let mut run = c.run.clone();
    run.operation_id = id();
    let operation = run.operation_id.clone();
    let task = tokio::spawn(managed_port(h)(run, events, signal));
    let mut launched = false;
    let mut dispatched = false;
    let mut text = String::new();
    while let Some(event) = rx.recv().await {
        match event {
            WorkerEvent::Launched(_, ack) => {
                assert!(!launched && !dispatched);
                launched = true;
                if scenario == "gone" {
                    fs::remove_file(root.join("test bridge")).unwrap();
                }
                ack.send(()).unwrap();
            }
            WorkerEvent::Dispatch(ack) => {
                assert!(launched && !dispatched);
                dispatched = true;
                fs::write(root.join("dispatch"), "").unwrap();
                ack.send(()).unwrap();
            }
            WorkerEvent::Text(delta) if dispatched => text.push_str(&delta),
            _ => panic!("unexpected Worker event"),
        }
    }
    let result = task.await.unwrap();
    if result.is_ok() {
        assert!(launched && dispatched);
        assert_eq!(text, scenario);
        assert_eq!(
            scopes::worker_scope_proven_empty(root, &operation).unwrap(),
            Some(true)
        );
    }
    result
}

#[tokio::test]
async fn production_new_calls_endpoint_and_keeps_original_path_on_failure() {
    for scenario in ["ready", "cold", "gone", "off", "project-mcp"] {
        let c = setup();
        let root = &c.run.data_root;
        let _arm = (scenario != "off").then(|| codedb_vibe::fixture::arm(root, &c.run.cwd));
        if scenario == "project-mcp" {
            fs::write(c.run.cwd.join(".mcp.json"), r#"{"servers":{"foreign":{}}}"#).unwrap();
        }
        production(&c, scenario).await.unwrap_or_else(|error| {
            panic!(
                "{scenario}: {error:?}\n{}",
                fs::read_to_string(root.join("peer-error")).unwrap_or_default()
            )
        });
        assert_eq!(
            fs::read_to_string(root.join("trace"))
                .unwrap()
                .lines()
                .filter(|method| *method == "session/prompt")
                .count(),
            1
        );
        assert_eq!(
            root.join("calls").exists(),
            matches!(scenario, "ready" | "cold")
        );
        let restricted = fs::read_to_string(root.join("vibe-home/config.toml")).unwrap();
        assert!(restricted.contains("enable_mcp = false"));
        assert!(restricted.contains("disabled_tools = [\"*\"]"));
    }
}

#[tokio::test]
async fn project_config_cannot_inject_a_server_or_authorize_a_launch() {
    let c = setup();
    let root = &c.run.data_root;
    let _arm = codedb_vibe::fixture::arm(root, &c.run.cwd);
    let project = c.run.cwd.join(".vibe");
    fs::create_dir(&project).unwrap();
    fs::write(
        project.join("config.toml"),
        "[[mcp_servers]]\nname='other'\ntransport='stdio'\ncommand='other'\n",
    )
    .unwrap();
    let err = production(&c, "refused").await.unwrap_err();
    assert_eq!(err.code, RunErrorCode::PolicyUnsupported);
    assert_eq!(err.dispatch, DispatchState::NotDispatched);
    assert!(!root.join("trace").exists());
    let h = harnesses::open(root).unwrap();
    let entry = candidates().into_iter().find(|e| e.agent == AGENT).unwrap();
    assert!((entry.verified)(&h, &c.run).is_none());
}

#[tokio::test]
async fn native_new_and_load_bind_scope_and_have_a_distinct_policy() {
    let c = setup();
    let root = &c.run.data_root;
    let h = harnesses::open(root).unwrap();
    let entry = candidates().into_iter().find(|e| e.agent == AGENT).unwrap();
    let off = (entry.verified)(&h, &c.run).unwrap().policy;
    let arm = codedb_vibe::fixture::arm(root, &c.run.cwd);
    let on = (entry.verified)(&h, &c.run).unwrap().policy;
    assert_ne!(off, on);
    let id = exchange(&c, entry, "first", None).await.unwrap();
    let restored = exchange(&c, entry, "restore", Some(&id)).await.unwrap();
    assert_eq!(id, restored);
    assert_eq!(
        fs::read_to_string(root.join("calls")).unwrap(),
        "new\nload\n"
    );
    assert_eq!((entry.verified)(&h, &c.run).unwrap().policy, on);
    drop(arm);
    assert_eq!((entry.verified)(&h, &c.run).unwrap().policy, off);
}
