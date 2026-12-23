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
#[allow(dead_code, reason = "Standalone tests mount selected Host modules")]
#[path = "../src/db/shared.rs"]
mod db;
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
#[path = "../src/workers/execution/mod.rs"]
mod worker_execution;
#[path = "../src/workers/contract/mod.rs"]
mod worker_runtime_contract;
use harnesses::catalog;
use reylo::sqlx::{
    self,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use sakti_protocol::{AgentAvailability, AgentConfiguration, AgentSelection};
use sakti_runtime_contract::{
    ContextExchange, DispatchState as D, RunErrorCode as E, RunEvent, RunPort, RunPurpose,
    RunRequest,
};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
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
        Self::through(&self.h.run_port(), r).await
    }
    async fn through(
        port: &RunPort,
        r: RunRequest,
    ) -> (
        String,
        Result<sakti_runtime_contract::RunCompletion, sakti_runtime_contract::RunFailure>,
    ) {
        let (_stop, rx) = watch::channel(false);
        let (tx, mut events) = mpsc::channel(1);
        let run = port(r, tx, rx);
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
    // A receipt-valid synthetic Antigravity package plus the controlled ACP peer
    // still cannot start either role. The descriptor/version is not policy.
    // A synthetic codex-acp peer must also never be invoked by Codex's native role runner.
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
        let mut unsupported = run.clone();
        unsupported.selection.configuration.agent_id = "antigravity".into();
        let failure = host.invoke(unsupported).await.1.unwrap_err();
        assert_eq!(
            (failure.code, failure.dispatch),
            (E::PolicyUnsupported, D::NotDispatched)
        );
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

// Exercise the real role SQL, private cwd checks, ACP loop and callback.
// A test port cannot bypass the extension/claim checks by guessing a UUID.
async fn review_request(host: &Host, agent: &str) -> RunRequest {
    let mut request = host.request();
    request.purpose = RunPurpose::Verify;
    request.selection.configuration.agent_id = agent.into();
    request.history.clear();
    request.cwd = host.root.join(format!("verify-{}", request.attempt_id));
    fs::create_dir(&request.cwd).unwrap();
    fs::set_permissions(&request.cwd, fs::Permissions::from_mode(0o700)).unwrap();
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(host.root.join("host.sqlite3"))
                .create_if_missing(true)
                .foreign_keys(true),
        )
        .await
        .unwrap();
    sqlx::raw_sql(concat!(
        "PRAGMA foreign_keys=ON;",
        include_str!("fixtures/schema/missions.sql"),
        include_str!("fixtures/schema/delivery-gate.sql"),
        include_str!("fixtures/schema/specify.sql"),
        include_str!("fixtures/schema/build.sql"),
        include_str!("fixtures/schema/lifecycle.sql"),
        include_str!("fixtures/schema/verify.sql"),
        include_str!("fixtures/schema/agent-roles.sql"),
        "INSERT INTO mission_proposals VALUES(1,'p','o',1);
         INSERT INTO mission_revisions VALUES('p',1,'{}','[]');
         INSERT INTO mission_approvals VALUES(1,'m','p',1,'c','{}','{}');
         INSERT INTO mission_delivery_gate VALUES('m',1,1,'b');
         INSERT INTO specify_revisions VALUES('m',1,'user',NULL,'{}');
         INSERT INTO specify_approvals VALUES('m',1);
         INSERT INTO build_authorizations VALUES('b','m',1,'{}','ready',NULL);
         INSERT INTO lifecycle_state VALUES('b','verify',1,1,'r',0,NULL);
         INSERT INTO lifecycle_reviews VALUES('r','b',1,'{}',NULL);
         INSERT INTO verify_inputs VALUES('r',lower(hex(zeroblob(32))));"
    ))
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO verify_runs(run_id,review_id,kind,state) VALUES(?,'r','review','running')",
    )
    .bind(&request.attempt_id)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO verify_reviewer_bindings VALUES(?,?)")
        .bind(&request.attempt_id)
        .bind(serde_json::to_string(&request.selection).unwrap())
        .execute(&db)
        .await
        .unwrap();
    db.close().await;
    request
}

async fn exercise_review(host: &Host, agent: &str, mode: &str, calls: usize) {
    let request = review_request(host, agent).await;
    let observed = Arc::new(AtomicUsize::new(0));
    let counter = observed.clone();
    let db = host.root.join("host.sqlite3");
    let park = mode == "stale";
    let port = harnesses::toolkits::verify_snapshot(
        &host.h,
        &request.attempt_id,
        &request.selection,
        Arc::new(move |project, path| {
            let db = db.clone();
            counter.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                assert_eq!(project, "33333333-3333-4333-8333-333333333333");
                if path == "missing.txt" {
                    return Err("file_unavailable");
                }
                assert_eq!(path, "docs/check.txt");
                if park {
                    let pool = SqlitePoolOptions::new()
                        .max_connections(1)
                        .connect_with(SqliteConnectOptions::new().filename(db))
                        .await
                        .unwrap();
                    sqlx::query("UPDATE lifecycle_state SET resume_required=1")
                        .execute(&pool)
                        .await
                        .unwrap();
                    pool.close().await;
                }
                Ok(format!("{project}/{path}: frozen"))
            })
        }),
    );

    for field in ["attempt", "selection", "purpose"] {
        let mut wrong = request.clone();
        match field {
            "attempt" => wrong.attempt_id = Uuid::new_v4().to_string(),
            "selection" => wrong.selection.configuration.model = Some("wrong".into()),
            _ => wrong.purpose = RunPurpose::Specify,
        }
        let error = Host::through(&port, wrong).await.1.unwrap_err();
        assert_eq!(
            (error.code, error.dispatch),
            (E::PolicyUnsupported, D::NotDispatched)
        );
    }
    let (text, result) = Host::through(&port, request.clone()).await;
    assert_eq!(text, "peer-checked", "{mode}: {result:?}");
    if matches!(mode, "malformed" | "stale") {
        let error = result.unwrap_err();
        assert_eq!((error.code, error.dispatch), (E::Protocol, D::Dispatched));
    } else {
        result.unwrap();
    }
    let replay = Host::through(&port, request).await.1.unwrap_err();
    assert_eq!(
        (replay.code, replay.dispatch),
        (E::PolicyUnsupported, D::NotDispatched)
    );
    assert_eq!(observed.load(Ordering::SeqCst), calls, "{mode}");
    host.h.shutdown().await.unwrap();
}

#[tokio::test]
async fn verify_requires_explicit_snapshot_negotiation_and_denies_every_other_tool() {
    for (mode, calls) in [("scoped", 2), ("legacy", 0), ("malformed", 0), ("stale", 1)] {
        let host = Host::new();
        host.fake(mode);
        fs::write(
            host.peer.join("vibe-acp"),
            include_bytes!("harnesses_service_fixtures/snapshot.py"),
        )
        .unwrap();
        exercise_review(&host, "mistral-vibe", mode, calls).await;
    }
}

#[test]
fn native_pi_verifies_exact_activation_without_discovery() {
    let status = std::process::Command::new("python3")
        .args(["-I", "-B"])
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/harnesses_service_fixtures/snapshot.py"
        ))
        .arg("launch")
        .arg(std::env::current_exe().unwrap())
        .status()
        .unwrap();
    assert!(status.success());
}

#[tokio::test]
#[ignore = "parent supplies an isolated PATH with a synthetic Pi installation"]
async fn snapshot_pi_child() {
    let bin = PathBuf::from(std::env::var_os("SAKTI_SNAPSHOT_PEER").unwrap());
    for (mode, calls) in [("scoped", 1), ("unconfirmed", 0)] {
        let host = Host::new();
        fs::write(bin.join("mode"), mode).unwrap();
        exercise_review(&host, "pi", mode, calls).await;
    }
    let host = Host::new();
    let request = review_request(&host, "pi").await;
    fs::write(bin.join("mode"), "cancel").unwrap();
    let (stop, rx) = watch::channel(false);
    let (tx, _) = mpsc::channel(1);
    let job = tokio::spawn(host.h.run_port()(request, tx, rx));
    let pid = timeout(Duration::from_secs(12), async {
        loop {
            if let Ok(text) = fs::read_to_string(bin.join("child"))
                && let Ok(pid) = text.parse::<u32>()
            {
                break pid;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Pi started a descendant after dispatch");
    stop.send_replace(true);
    let error = job.await.unwrap().unwrap_err();
    assert_eq!((error.code, error.dispatch), (E::Cancelled, D::Dispatched));
    assert!(!Path::new(&format!("/proc/{pid}")).exists());
    fs::write(bin.join("verified"), "ok").unwrap();
}

#[tokio::test]
async fn exact_configuration_context_frames_and_conservative_dispatch() {
    // Pre-dispatch failures can fall through to another candidate. Keep the
    // fake peer as the only Vibe candidate even on a developer machine.
    const ISOLATED: &str = "SAKTI_TEST_ISOLATED_VIBE_DISPATCH";
    if std::env::var_os(ISOLATED).is_none() {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(
            std::env::split_paths(&path)
                .filter(|dir| !dir.join("vibe-acp").is_file() && !dir.join("vibe").is_file()),
        )
        .unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "exact_configuration_context_frames_and_conservative_dispatch",
            ])
            .env(ISOLATED, "1")
            .env("PATH", path)
            .env_remove("SAKTI_VIBE_ACP_BIN")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        return;
    }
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
        let e = res.expect_err(mode);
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
    let rejected = body(
        c.post(&url)
            .header("content-type", "application/json")
            .body(
                json!({"request_id": Uuid::new_v4().to_string(), "expected_version":"0.0.36"})
                    .to_string(),
            )
            .send()
            .await
            .unwrap(),
        422,
    )
    .await;
    assert_eq!(rejected["code"], "unsupported_platform");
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

#[tokio::test]
async fn codex_role_runner_enforces_stripped_catalog_and_rpc_guards() {
    harnesses::codex_role_tests::assert_role_runner_guards().await;
}
