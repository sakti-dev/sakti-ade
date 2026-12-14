//! Real JSON-RPC subprocesses and HTTP on loopback; never install or authenticate a provider.
#![allow(
    dead_code,
    unused_imports,
    reason = "Host dependencies used by Worker adapters"
)]
#[path = "../src/agents/mod.rs"]
mod agents;
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[path = "../src/harnesses/mod.rs"]
mod harnesses;
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
#[path = "../src/plan/mod.rs"]
mod plan;
#[path = "../src/projects/mod.rs"]
mod projects;
#[path = "../src/missions/work_slices/mod.rs"]
mod work_slices;
#[path = "../src/worker_execution/mod.rs"]
mod worker_execution;
#[path = "../src/worker_runtime_contract.rs"]
mod worker_runtime_contract;
use builds::db;
use harnesses::catalog_view;
use sakti_protocol::{AgentAvailability, AgentConfiguration, AgentSelection};
use sakti_runtime_contract::{
    ContextExchange, DispatchState as D, RunErrorCode as E, RunEvent, RunPurpose, RunRequest,
};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{mpsc, watch},
    time::{sleep, timeout},
};
use uuid::Uuid;

struct Host {
    root: PathBuf,
    peer: PathBuf,
    h: harnesses::Harnesses,
}
impl Host {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("sakti-adapters-{}", Uuid::new_v4()));
        let peer = root.join("harnesses/mistral-vibe/3.2.1/.venv/bin");
        fs::create_dir_all(&peer).unwrap();
        fs::create_dir(root.join("cwd")).unwrap();
        Self {
            h: harnesses::open(&root).unwrap(),
            root,
            peer,
        }
    }
    fn fake(&self, mode: &str) {
        let exe = self.peer.join("vibe-acp");
        fs::write(&exe, include_bytes!("../src/harnesses/testing/peer.py")).unwrap();
        fs::set_permissions(exe, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(self.peer.join("mode"), mode).unwrap();
    }
    fn request(&self) -> RunRequest {
        RunRequest {
            attempt_id: Uuid::new_v4().to_string(),
            purpose: RunPurpose::Specify,
            cwd: self.root.join("cwd"),
            data_dir: self.root.clone(),
            instructions: "Rules".into(),
            prompt: "/export".into(),
            history: vec![ContextExchange {
                user: "prior exact".into(),
                assistant: "response".into(),
            }],
            selection: AgentSelection {
                configuration: AgentConfiguration {
                    agent_id: "mistral-vibe".into(),
                    model: None,
                    options: Default::default(),
                },
                profile_id: None,
            },
        }
    }
    async fn invoke(
        &self,
        r: RunRequest,
    ) -> (
        String,
        Result<sakti_runtime_contract::RunCompletion, sakti_runtime_contract::RunFailure>,
    ) {
        let (_stop, rx) = watch::channel(false);
        let (tx, mut events) = mpsc::channel(1);
        let run = self.h.run_port()(r, tx, rx);
        let (result, msg) = tokio::join!(run, async {
            let mut s = String::new();
            while let Some(RunEvent::TextDelta(text)) = events.recv().await {
                s += &text;
            }
            s
        });
        (msg, result)
    }
    async fn server(&self) -> String {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let router = harnesses::router(self.h.clone());
        tokio::spawn(async move {
            axum::serve(l, router).await.unwrap();
        });
        base
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
async fn body(response: reqwest::Response, status: u16) -> Value {
    assert_eq!(response.status().as_u16(), status);
    assert_eq!(response.headers()["cache-control"], "no-store");
    serde_json::from_slice(&response.bytes().await.unwrap()).unwrap()
}
#[tokio::test]
async fn configured_default_preflight_publishes_without_prompting() {
    let host = Host::new();
    host.fake("normal");
    host.h.preflight_default().await.unwrap();
    assert_eq!(
        host.h.catalog().await.unwrap().agents[2].availability,
        AgentAvailability::Available
    );
    let calls = fs::read_to_string(host.peer.join("calls")).unwrap();
    assert!(calls.contains("session/new") && !calls.contains("session/prompt"));
    host.h.shutdown().await.unwrap();
}

#[tokio::test]
async fn explicit_probe_discovers_real_session_and_no_catalog_side_effect() {
    let host = Host::new();
    host.fake("normal");
    let base = host.server().await;
    let c = reqwest::Client::new();
    assert_eq!(
        host.h
            .catalog()
            .await
            .unwrap()
            .agents
            .iter()
            .map(|a| a.agent_id.as_str())
            .collect::<Vec<_>>(),
        ["antigravity", "codex", "mistral-vibe", "pi"]
    );
    assert!(!host.peer.join("calls").exists());
    let p = body(
        c.post(format!("{base}/v1/agents/mistral-vibe/probe"))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(p["status"], "ready");
    assert_eq!(p["catalog"]["models"][1]["model_id"], "b");
    assert_eq!(
        host.h.catalog().await.unwrap().agents[2].availability,
        AgentAvailability::Available
    );
    assert!(
        !fs::read_to_string(host.peer.join("calls"))
            .unwrap()
            .contains("prompt")
    );
    host.fake("auth");
    let p = body(
        c.post(format!("{base}/v1/agents/mistral-vibe/probe"))
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(p["status"], "auth_required");
    assert!(!p.to_string().contains("secret_should_not_escape"));
    let err = body(
        c.post(format!("{base}/v1/agents/unknown/probe"))
            .send()
            .await
            .unwrap(),
        404,
    )
    .await;
    assert_eq!(err["code"], "unknown_agent");
    host.h.shutdown().await.unwrap();
}
#[tokio::test]
async fn role_ports_reject_unproven_tools_private_cwd_drift_and_stale_probe() {
    let host = Host::new();
    host.fake("config");
    host.h.preflight_default().await.unwrap();
    // Receipt-valid synthetic Worker packages plus the controlled ACP peer
    // still cannot start either role. The descriptor/version is not policy.
    let mut calls = Vec::new();
    for agent in ["codex", "antigravity"] {
        harnesses::worker_rpc::fixture::install_with_peer(
            &host.root,
            agent,
            include_bytes!("../src/harnesses/testing/peer.py"),
        );
        let base = host.root.join("harnesses").join(agent);
        let receipt: Value =
            serde_json::from_slice(&fs::read(base.join("active.json")).unwrap()).unwrap();
        let executable = base
            .join("versions")
            .join(receipt["op"].as_str().unwrap())
            .join(receipt["relative"].as_str().unwrap())
            .canonicalize()
            .unwrap();
        calls.push(executable.parent().unwrap().join("calls"));
    }
    let prompted = || {
        fs::read_to_string(host.peer.join("calls"))
            .unwrap()
            .lines()
            .filter(|line| *line == "session/prompt")
            .count()
    };
    for purpose in [RunPurpose::Plan, RunPurpose::Verify] {
        let mut run = host.request();
        run.purpose = purpose;
        run.history.clear();
        run.cwd = if purpose == RunPurpose::Verify {
            host.root.join(format!("verify-{}", run.attempt_id))
        } else {
            host.root.join("plan-cwd")
        };
        fs::create_dir(&run.cwd).unwrap();
        fs::set_permissions(&run.cwd, fs::Permissions::from_mode(0o700)).unwrap();
        run.selection.configuration.model = Some("b".into());
        run.selection.configuration.options = [("reasoning_effort".into(), "high".into())]
            .into_iter()
            .collect();
        let before = prompted();
        for agent in ["codex", "antigravity"] {
            let mut unsupported = run.clone();
            unsupported.selection.configuration.agent_id = agent.into();
            let failure = host.invoke(unsupported).await.1.unwrap_err();
            assert_eq!(
                (failure.code, failure.dispatch),
                (E::PolicyUnsupported, D::NotDispatched)
            );
        }
        assert!(calls.iter().all(|file| !file.exists()));
        let foreign = run.cwd.join("untrusted");
        fs::write(&foreign, "never include this file").unwrap();
        let failure = host.invoke(run.clone()).await.1.unwrap_err();
        assert_eq!(
            (failure.code, failure.dispatch),
            (E::PolicyUnsupported, D::NotDispatched)
        );
        fs::remove_file(&foreign).unwrap();
        let mut unavailable = run.clone();
        unavailable.selection.configuration.model = Some("not-in-catalog".into());
        let failure = host.invoke(unavailable).await.1.unwrap_err();
        assert_eq!(
            (failure.code, failure.dispatch),
            (E::UnsupportedConfiguration, D::NotDispatched)
        );
        assert_eq!(prompted(), before);
        let (text, result) = host.invoke(run.clone()).await;
        assert_eq!(text, "hello");
        result.unwrap();
        assert_eq!(prompted(), before + 1);
        if purpose == RunPurpose::Verify {
            // Replace the executable without reprobe; no alternate candidate.
            fs::remove_file(host.peer.join("vibe-acp")).unwrap();
            host.fake("normal");
            let failure = host.invoke(run).await.1.unwrap_err();
            assert_eq!(
                (failure.code, failure.dispatch),
                (E::Unavailable, D::NotDispatched)
            );
            assert_eq!(prompted(), before + 1);
        }
    }
    host.h.shutdown().await.unwrap();
}

#[tokio::test]
async fn exact_configuration_context_frames_and_conservative_dispatch() {
    let host = Host::new();
    host.fake("config");
    let mut req = host.request();
    req.selection.configuration.model = Some("b".into());
    req.selection
        .configuration
        .options
        .insert("reasoning_effort".into(), "high".into());
    let (out, res) = host.invoke(req.clone()).await;
    assert_eq!(out, "hello");
    assert_eq!(res.unwrap().provider_session_id.as_deref(), Some("fixture"));
    let prompt = fs::read_to_string(host.peer.join("prompt")).unwrap();
    assert!(prompt.contains("prior exact") && prompt.contains("/export"));
    host.fake("ignore");
    let (_, res) = host.invoke(req).await;
    let e = res.unwrap_err();
    assert_eq!(
        (e.code, e.dispatch),
        (E::UnsupportedConfiguration, D::NotDispatched)
    );
    for (mode, code, dispatch) in [
        ("malformed", E::Protocol, D::NotDispatched),
        ("oversized", E::Protocol, D::NotDispatched),
        ("auth", E::AuthRequired, D::NotDispatched),
        ("exit", E::Protocol, D::Dispatched),
        ("excess", E::ReplyTooLarge, D::Dispatched),
    ] {
        host.fake(mode);
        let (_, res) = host.invoke(host.request()).await;
        let e = res.unwrap_err();
        assert_eq!((e.code, e.dispatch), (code, dispatch), "{mode}");
    }
    for (mode, n) in [("flood", 5), ("max", 32768)] {
        host.fake(mode);
        let (out, res) = host.invoke(host.request()).await;
        assert!(res.is_ok());
        assert_eq!(out.len(), n);
    }
}
#[tokio::test]
async fn explicit_stop_and_host_shutdown_reap_grandchildren_before_return() {
    for shutdown in [false, true] {
        let host = Host::new();
        host.fake("child");
        let (stop, rx) = watch::channel(false);
        let (tx, _) = mpsc::channel(1);
        let job = tokio::spawn(host.h.run_port()(host.request(), tx, rx));
        let p = host.peer.join("child.pid");
        let pid = timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(s) = fs::read_to_string(&p)
                    && let Ok(n) = s.parse::<i32>()
                {
                    break n;
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        if shutdown {
            host.h.shutdown().await.unwrap();
        } else {
            stop.send(true).unwrap();
        }
        let err = job.await.unwrap().unwrap_err();
        assert_eq!((err.code, err.dispatch), (E::Cancelled, D::Dispatched));
        assert!(
            !Path::new(&format!("/proc/{pid}")).exists(),
            "descendant survived"
        );
    }
}
#[tokio::test]
async fn status_is_offline_version_checked_and_interrupted_operations_survive_restart() {
    let host = Host::new();
    let base = host.server().await;
    let c = reqwest::Client::new();
    let url = format!("{base}/v1/agents/pi/installation");
    let state = body(c.get(&url).send().await.unwrap(), 200).await;
    assert_eq!(state["state"], "not_installed");
    let id = Uuid::new_v4().to_string();
    let bad = json!({"request_id":id,"expected_version":"latest"}).to_string();
    let err = body(
        c.post(&url)
            .header("content-type", "application/json")
            .body(bad)
            .send()
            .await
            .unwrap(),
        409,
    )
    .await;
    assert_eq!(err["code"], "registry_version_conflict");
    let mut interrupted = state;
    interrupted["state"] = json!("installing");
    interrupted["request_id"] = json!(id);
    fs::write(
        host.root.join("harnesses/operations.json"),
        json!({"by_id":{(id.clone()):interrupted},"latest":{"pi":id}}).to_string(),
    )
    .unwrap();
    let h = harnesses::open(&host.root).unwrap();
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/v1/agents/pi/installation",
        l.local_addr().unwrap()
    );
    tokio::spawn(async move { axum::serve(l, harnesses::router(h)).await.unwrap() });
    let replay = body(
        c.post(url)
            .header("content-type", "application/json")
            .body(json!({"request_id":id,"expected_version":"0.0.36"}).to_string())
            .send()
            .await
            .unwrap(),
        200,
    )
    .await;
    assert_eq!(replay["error_code"], "interrupted");
}
