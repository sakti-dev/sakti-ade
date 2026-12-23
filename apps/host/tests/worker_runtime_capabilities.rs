//! Real Worker composition and installation inventory; non-Vibe ports are stubs.
#![allow(dead_code, unused_imports)]
#[path = "../src/agents/mod.rs"]
mod agents;
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[path = "../src/workers/execution/dispatch.rs"]
mod dispatch;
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
#[path = "../src/workers/contract/mod.rs"]
mod worker_runtime_contract;

#[allow(dead_code, reason = "Standalone tests mount selected Host modules")]
#[path = "../src/db/shared.rs"]
mod db;
use dispatch::{Backend, CapabilityProbe, managed_port_with_backends, router};
use harnesses::catalog;
use lifecycle_contract::{AttemptKey, BuildKey, PermissionMode, SliceDeclaration};
use mission_diff_fixtures::{BUILD, MISSION, PROJECT};
use reylo::sqlx;
use sakti_protocol::{AgentConfiguration, AgentSelection};
use sakti_runtime_contract::{DispatchState, RunErrorCode as Code, RunFailure};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, watch};
use worker_execution::{WorkerPort, WorkerRun};
use worker_execution_fixtures::{Case, id, start, stop};
use worker_runtime_contract::{Enforcement, Mode, ModeCapability, ProviderCapability, Resume};

fn fixture() -> Value {
    serde_json::from_str(include_str!("../src/workers/contract/fixtures/cases.json")).unwrap()
}

fn provider(agent: &str) -> ProviderCapability {
    let mut value: ProviderCapability =
        serde_json::from_value(fixture()["catalog"]["providers"][0].clone()).unwrap();
    value.agent_id = agent.to_owned();
    value
}

fn probe(value: ProviderCapability) -> CapabilityProbe {
    Arc::new(move |_| value.clone())
}

async fn run(f: &Case, agent: &str) -> WorkerRun {
    let attempt_id = f.reserve("api").await;
    WorkerRun {
        native_epoch: None,
        required_skills: String::new(),
        build: BuildKey {
            mission_id: MISSION.into(),
            build_id: BUILD.into(),
            spec_revision: 1,
        },
        cwd: f.path(&attempt_id),
        attempt: AttemptKey {
            build_id: BUILD.into(),
            slice_id: "api".into(),
            project_id: PROJECT.into(),
            attempt_id,
        },
        selection: AgentSelection {
            configuration: AgentConfiguration {
                agent_id: agent.into(),
                model: Some("large".into()),
                options: [("thinking".into(), "medium".into())].into(),
            },
            profile_id: Some(id()),
        },
        data_root: f.data.clone(),
        permission_mode: PermissionMode::FullAccess,
        operation_id: id(),
        slice: SliceDeclaration {
            worker: None,
            id: "api".into(),
            project_id: PROJECT.into(),
            title: "test".into(),
            objective: "test".into(),
            depends_on: vec![],
        },
        specification: serde_json::from_value(json!({
            "mission_id": MISSION, "revision": 1, "origin": "user", "source_turn_id": null,
            "content": {"markdown": "implement tests", "projects": []}
        }))
        .unwrap(),
        checkpoint: None,
        answer: None,
        follow_up: None,
    }
}

type Calls = Arc<Mutex<Vec<WorkerRun>>>;

fn backend(capability: CapabilityProbe, calls: &Calls) -> Backend {
    let calls = calls.clone();
    Backend {
        capability,
        port: Arc::new(move |run, _, _| {
            calls.lock().unwrap().push(run);
            Box::pin(async { Ok(()) })
        }),
    }
}

async fn invoke(port: &WorkerPort, run: WorkerRun) -> Result<(), RunFailure> {
    let (tx, mut rx) = mpsc::channel(4);
    let (_guard, stop) = watch::channel(false);
    let result = port(run, tx, stop).await;
    assert!(rx.recv().await.is_none(), "unexpected provider activity");
    result
}

fn pre(code: Code) -> Result<(), RunFailure> {
    Err(RunFailure {
        code,
        dispatch: DispatchState::NotDispatched,
    })
}

fn install(f: &Case, mode: &str) -> PathBuf {
    let bin = f.peer(mode);
    let base = f.data.join("harnesses");
    let active: Value =
        serde_json::from_slice(&fs::read(base.join("mistral-vibe/active.json")).unwrap()).unwrap();
    let op = active["op"].as_str().unwrap();
    let ledger = json!({
        "latest": {"mistral-vibe": op},
        "by_id": {(op): {
            "agent_id": "mistral-vibe", "requested_version": "3.2.1", "request_id": op,
            "active_version": "3.2.1", "state": "installed", "error_code": null
        }}
    });
    fs::write(base.join("operations.json"), ledger.to_string()).unwrap();
    bin
}

#[tokio::test]
async fn distinct_ports_receive_exact_frozen_attempts_without_using_a_default() {
    let f = Case::new(&["api"]).await;
    let mut request = run(&f, "pi").await;
    let pi = Calls::default();
    let other = Calls::default();
    let port = managed_port_with_backends(
        harnesses::open(&f.data).unwrap(),
        vec![
            backend(probe(provider("pi")), &pi),
            backend(probe(provider("antigravity")), &other),
        ],
    );
    assert_eq!(invoke(&port, request.clone()).await, Ok(()));
    assert!(other.lock().unwrap().is_empty());
    {
        let calls = pi.lock().unwrap();
        assert_eq!(calls.len(), 1);
        let observed = &calls[0];
        assert_eq!(observed.build, request.build);
        assert_eq!(observed.attempt, request.attempt);
        assert_eq!(observed.cwd, request.cwd);
        assert_eq!(observed.operation_id, request.operation_id);
        assert_eq!(observed.permission_mode, request.permission_mode);
        assert_eq!(observed.selection, request.selection);
    }
    request.selection.configuration.agent_id = "antigravity".into();
    request.operation_id = id();
    assert_eq!(invoke(&port, request.clone()).await, Ok(()));
    assert_eq!(other.lock().unwrap()[0].selection, request.selection);
    assert_eq!(pi.lock().unwrap().len(), 1);
    assert_eq!(other.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn unavailable_unsupported_and_changed_identity_never_fall_back() {
    let f = Case::new(&["api"]).await;
    let mut request = run(&f, "pi").await;
    let h = harnesses::open(&f.data).unwrap();
    let calls = Calls::default();
    let descriptor = Arc::new(Mutex::new(provider("pi")));
    let current = descriptor.clone();
    let read: CapabilityProbe = Arc::new(move |_| current.lock().unwrap().clone());
    let port = managed_port_with_backends(h.clone(), vec![backend(read.clone(), &calls)]);
    descriptor.lock().unwrap().ready = false;
    assert_eq!(invoke(&port, request.clone()).await, pre(Code::Unavailable));
    let unsupported = pre(Code::PolicyUnsupported);
    request.permission_mode = PermissionMode::AskForApproval;
    assert_eq!(invoke(&port, request.clone()).await, unsupported);
    request.permission_mode = PermissionMode::FullAccess;
    request.selection.configuration.agent_id = "unregistered".into();
    assert_eq!(invoke(&port, request.clone()).await, unsupported);
    request.selection.configuration.agent_id = "antigravity".into();
    *descriptor.lock().unwrap() = provider("antigravity");
    assert_eq!(invoke(&port, request.clone()).await, unsupported);
    for extra in ["antigravity", "mistral-vibe"] {
        let duplicate = managed_port_with_backends(
            h.clone(),
            vec![
                backend(read.clone(), &calls),
                backend(probe(provider(extra)), &calls),
            ],
        );
        assert_eq!(invoke(&duplicate, request.clone()).await, unsupported);
    }
    assert!(calls.lock().unwrap().is_empty());
    *descriptor.lock().unwrap() = provider("pi");
    request.selection.configuration.agent_id = "pi".into();
    assert_eq!(invoke(&port, request).await, Ok(()));
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn exact_restricted_policy_is_required_and_cannot_be_inferred_from_ready() {
    let f = Case::new(&["api"]).await;
    let mut request = run(&f, "pi").await;
    let h = harnesses::open(&f.data).unwrap();
    let calls = Calls::default();
    let mut pi: ProviderCapability =
        serde_json::from_value(fixture()["catalog"]["providers"][1].clone()).unwrap();
    pi.ready = true;
    pi.blocker = None;
    let port = managed_port_with_backends(h.clone(), vec![backend(probe(pi.clone()), &calls)]);
    let unsupported = pre(Code::PolicyUnsupported);
    assert_eq!(invoke(&port, request.clone()).await, unsupported);
    request.permission_mode = PermissionMode::AcceptEdits;
    assert_eq!(invoke(&port, request.clone()).await, unsupported);
    request.permission_mode = PermissionMode::AskForApproval;
    let mut duplicate = pi.clone();
    duplicate.modes.push(pi.modes[0].clone());
    let mut unsupported_source = provider("codex");
    unsupported_source.modes.clear();
    for descriptor in [duplicate, unsupported_source] {
        let invalid =
            managed_port_with_backends(h.clone(), vec![backend(probe(descriptor.clone()), &calls)]);
        let mut changed = request.clone();
        changed.selection.configuration.agent_id = descriptor.agent_id;
        assert_eq!(invoke(&invalid, changed).await, unsupported);
    }
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(invoke(&port, request).await, Ok(()));
    assert_eq!(
        calls.lock().unwrap()[0].permission_mode,
        PermissionMode::AskForApproval
    );
}

#[tokio::test]
async fn malformed_requests_never_enter_the_adapter() {
    let f = Case::new(&["api"]).await;
    let request = run(&f, "pi").await;
    let calls = Calls::default();
    let port = managed_port_with_backends(
        harnesses::open(&f.data).unwrap(),
        vec![backend(probe(provider("pi")), &calls)],
    );
    let mutations: &[fn(&mut WorkerRun)] = &[
        |r| r.cwd = r.data_root.clone(),
        |r| r.data_root = ".".into(),
        |r| r.attempt.attempt_id = id(),
        |r| r.attempt.build_id = id(),
        |r| r.slice.project_id = id(),
        |r| r.slice.id = "different".into(),
        |r| r.specification.mission_id = id(),
        |r| r.specification.revision += 1,
        |r| r.operation_id = "not-a-uuid".into(),
        |r| r.selection.profile_id = Some("bad".into()),
        // An override cannot carry even a syntactically valid Leader profile.
        |r| r.slice.worker = Some(r.selection.configuration.clone()),
        |r| {
            r.selection.profile_id = None;
            r.slice.worker = Some(r.selection.configuration.clone());
            r.selection.configuration.model = None;
        },
        |r| {
            r.selection.profile_id = None;
            r.slice.worker = Some(r.selection.configuration.clone());
            r.selection.configuration.options.clear();
        },
        |r| r.selection.configuration.model = Some(" ".into()),
        |r| r.selection.configuration.model = Some("é".repeat(129)),
        |r| r.selection.configuration.model = Some("large\nsmall".into()),
        |r| r.selection.configuration.options = [("mode".into(), "full_access".into())].into(),
        |r| r.selection.configuration.options = [("".into(), "x".into())].into(),
        |r| r.selection.configuration.options = [("thinking".into(), "x".repeat(257))].into(),
        |r| r.specification.content.markdown = "x".repeat(256 * 1024),
    ];
    for mutate in mutations {
        let mut bad = request.clone();
        mutate(&mut bad);
        assert_eq!(
            invoke(&port, bad).await,
            pre(Code::UnsupportedConfiguration)
        );
    }
    let (events, _rx) = mpsc::channel(1);
    let (signal, stop) = watch::channel(false);
    drop(signal);
    assert_eq!(
        port(request.clone(), events, stop).await,
        pre(Code::Cancelled)
    );
    let saved = request.cwd.with_extension("saved");
    fs::rename(&request.cwd, &saved).unwrap();
    std::os::unix::fs::symlink(saved, &request.cwd).unwrap();
    assert_eq!(
        invoke(&port, request).await,
        pre(Code::UnsupportedConfiguration)
    );
    assert!(calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn post_dispatch_failure_is_not_retried_or_reclassified() {
    let f = Case::new(&["api"]).await;
    let request = run(&f, "pi").await;
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let failure = RunFailure {
        code: Code::Timeout,
        dispatch: DispatchState::Dispatched,
    };
    let error = failure.clone();
    let port = managed_port_with_backends(
        harnesses::open(&f.data).unwrap(),
        vec![Backend {
            capability: probe(provider("pi")),
            port: Arc::new(move |_, _, _| {
                count.fetch_add(1, Ordering::SeqCst);
                let error = error.clone();
                Box::pin(async move { Err(error) })
            }),
        }],
    );
    assert_eq!(invoke(&port, request).await, Err(failure));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn composed_vibe_preserves_the_real_acknowledgements_and_mode_echo() {
    for mode in [
        "full_access",
        "missing-mode",
        "wrong-model",
        "wrong-option",
        "wrong-version",
    ] {
        let f = Case::new(&["api"]).await;
        let attempt = f.reserve("api").await;
        let h = harnesses::open(&f.data).unwrap();
        let bin = install(&f, mode);
        let db = f.db().await;
        if mode == "wrong-model" {
            sqlx::query(
                "UPDATE mission_approvals SET selection_json=json_set(
                 selection_json,'$.configuration.model','not-offered')",
            )
            .execute(&db)
            .await
            .unwrap();
        } else if mode == "wrong-option" {
            sqlx::query(
                "UPDATE mission_approvals SET selection_json=json_set(
                 selection_json,'$.configuration.options.thinking','not-offered')",
            )
            .execute(&db)
            .await
            .unwrap();
        } else if mode == "wrong-version" {
            let path = f.data.join("harnesses/mistral-vibe/active.json");
            let mut active: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            active["version"] = json!("other");
            fs::write(path, active.to_string()).unwrap();
        }
        let service = f
            .service(managed_port_with_backends(h.clone(), vec![]))
            .await;
        let pump = start(&service);
        let state = match mode {
            "full_access" => "completed",
            "missing-mode" => "paused",
            _ => "failed",
        };
        f.wait(&attempt, state).await;
        stop(pump).await;
        assert_eq!(bin.join("sent").exists(), mode == "full_access");
        if mode == "full_access" {
            assert_eq!(
                fs::read_to_string(bin.join("sent")).unwrap(),
                f.path(&attempt).to_str().unwrap()
            );
        }
        h.shutdown().await.unwrap();
    }
}

const URL: &str = "/v1/worker-runtime-capabilities";

async fn read(app: &axum::Router, method: reqwest::Method, status: u16) -> Value {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}{URL}", listener.local_addr().unwrap());
    let app = app.clone();
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let reply = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap()
        .request(method, url)
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status().as_u16(), status);
    if status == 405 {
        task.abort();
        return Value::Null;
    }
    assert_eq!(reply.headers()["cache-control"], "no-store");
    let body = serde_json::from_slice(&reply.bytes().await.unwrap()).unwrap();
    task.abort();
    body
}

fn files(path: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut entries = vec![];
    for entry in fs::read_dir(path).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() {
            entries.push((p.clone(), vec![]));
            entries.extend(files(&p));
        } else {
            entries.push((p.clone(), fs::read(p).unwrap()));
        }
    }
    entries.sort();
    entries
}

#[tokio::test]
async fn catalog_round_trips_without_probe_or_writes_and_rereads_installation() {
    let f = Case::new(&["api"]).await;
    let h = harnesses::open(&f.data).unwrap();
    let bin = install(&f, "full_access");
    let pi = serde_json::from_value(fixture()["catalog"]["providers"][1].clone()).unwrap();
    let app = router(h, vec![probe(pi)]);
    let before = files(&f.data);
    for _ in 0..2 {
        let response = read(&app, reqwest::Method::GET, 200).await;
        assert_eq!(response, fixture()["catalog"]);
    }
    read(&app, reqwest::Method::POST, 405).await;
    assert_eq!(before, files(&f.data));
    fs::write(bin.join("vibe-acp"), b"changed").unwrap();
    let response = read(&app, reqwest::Method::GET, 200).await;
    let vibe = &response["providers"][0];
    assert_eq!(vibe["ready"], false);
    assert_eq!(vibe["blocker"], "runtime_unavailable");
    assert_eq!(vibe["modes"], fixture()["catalog"]["providers"][0]["modes"]);
    assert!(!bin.join("sent").exists());
}

#[tokio::test]
async fn sorted_modes_and_providers_and_no_untrusted_failure_text() {
    let f = Case::new(&["api"]).await;
    let h = harnesses::open(&f.data).unwrap();
    let mut pi = provider("pi");
    for mode in [Mode::AcceptEdits, Mode::AskForApproval] {
        pi.modes.push(ModeCapability {
            mode,
            enforcement: Enforcement::HostBridge,
            restart_on_change: true,
            pending_action_resume: Resume::RequiresFreshApproval,
        });
    }
    let mut absent = provider("antigravity");
    absent.ready = false;
    absent.blocker = Some("/private/provider/secret".into());
    let app = router(h.clone(), vec![probe(pi.clone()), probe(absent)]);
    let providers = read(&app, reqwest::Method::GET, 200).await["providers"].clone();
    assert_eq!(providers[0]["agent_id"], "antigravity");
    assert_eq!(providers[0]["blocker"], "runtime_unavailable");
    assert_eq!(providers[1]["agent_id"], "mistral-vibe");
    assert_eq!(providers[2]["agent_id"], "pi");
    assert_eq!(providers[2]["modes"][0]["mode"], "ask_for_approval");
    assert_eq!(providers[2]["modes"][1]["mode"], "accept_edits");
    assert_eq!(providers[2]["modes"][2]["mode"], "full_access");
    for probes in [
        vec![probe(pi.clone()), probe(pi)],
        vec![probe(provider("mistral-vibe"))],
        vec![probe(provider("/private/provider/secret"))],
    ] {
        let app = router(h.clone(), probes);
        assert_eq!(
            read(&app, reqwest::Method::GET, 503).await,
            json!({"code":"store_unavailable"})
        );
    }
    fs::write(f.data.join("harnesses/operations.json"), "corrupt").unwrap();
    let app = router(h, vec![]);
    assert_eq!(
        read(&app, reqwest::Method::GET, 503).await,
        json!({"code":"store_unavailable"})
    );
}

async fn profile_fixture(f: &Case, profile: &str, model: &str) {
    let db = f.db().await;
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS agents_profiles(
             sequence INTEGER PRIMARY KEY, profile_id TEXT UNIQUE, name TEXT, configuration TEXT)",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO agents_profiles(profile_id,name,configuration) VALUES(?,'test',?)")
        .bind(profile)
        .bind(json!({"agent_id":"mistral-vibe","model":model,"options":{}}).to_string())
        .execute(&db)
        .await
        .unwrap();
}

#[tokio::test]
async fn changed_inherited_profile_does_not_authorize_a_worker() {
    let f = Case::new(&["api"]).await;
    let profile = id();
    profile_fixture(&f, &profile, "different").await;
    let db = f.db().await;
    sqlx::query(
        "UPDATE mission_approvals SET selection_json=json_set(selection_json,'$.profile_id',?)",
    )
    .bind(&profile)
    .execute(&db)
    .await
    .unwrap();
    let attempt = f.reserve("api").await;
    let h = harnesses::open(&f.data).unwrap();
    install(&f, "full_access");
    let s = f.service(managed_port_with_backends(h, vec![])).await;
    let pump = start(&s);
    f.wait(&attempt, "needs_attention").await;
    stop(pump).await;
    assert_eq!(f.count("worker_runs").await, 0);
}

#[tokio::test]
async fn same_project_two_assignments_and_unchanged_default_use_distinct_managed_ports() {
    let pi = json!({"agent_id":"pi","model":"p","options":{"thought_level":"low"}});
    let codex = json!({"agent_id":"codex","model":null,"options":{"reasoning":"medium"}});
    let f = Case::assigned(
        &["api", "tests", "legacy"],
        &[("api", pi.clone()), ("tests", codex.clone())],
        false,
    )
    .await;
    let profile = id();
    profile_fixture(&f, &profile, "large").await;
    let db = f.db().await;
    sqlx::query(
        "UPDATE mission_approvals SET selection_json=json_set(selection_json,'$.profile_id',?)",
    )
    .bind(&profile)
    .execute(&db)
    .await
    .unwrap();
    let a = f.reserve("api").await;
    let b = f.reserve("tests").await;
    let h = harnesses::open(&f.data).unwrap();
    install(&f, "full_access");
    let left = Calls::default();
    let right = Calls::default();
    let s = f
        .service(managed_port_with_backends(
            h,
            vec![
                backend(probe(provider("pi")), &left),
                backend(probe(provider("codex")), &right),
            ],
        ))
        .await;
    let pump = start(&s);
    f.wait(&a, "completed").await;
    f.wait(&b, "completed").await;
    f.receipt("api").await;
    f.receipt("tests").await;
    let legacy = f.claim().await;
    f.wait(&legacy.attempt_id, "completed").await;
    stop(pump).await;
    for (calls, key, expected) in [(left, a, pi), (right, b, codex)] {
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].attempt.attempt_id, key);
        assert_eq!(
            serde_json::to_value(&calls[0].selection).unwrap(),
            json!({"configuration":expected,"profile_id":null})
        );
    }
    let list = f.http(&s).await.get().await;
    assert_eq!(
        list["workers"][2]["selection"],
        json!({"agent_id":"mistral-vibe","model":"large","source":"mission_default","frozen":true})
    );
    let original: String =
        sqlx::query_scalar("SELECT selection_json FROM worker_control WHERE attempt_id=?")
            .bind(&legacy.attempt_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&original).unwrap()["profile_id"],
        profile
    );
}

#[tokio::test]
async fn unsupported_and_unavailable_slice_never_fall_back() {
    for (mode, state, blocker) in [
        ("full_access", "failed", "runtime_unavailable"),
        ("ask_for_approval", "paused", "policy_unsupported"),
    ] {
        let worker = json!({"agent_id":"codex","model":null,"options":{}});
        let f = Case::assigned(&["api"], &[("api", worker)], false).await;
        let key = f.reserve("api").await;
        let mut descriptor = provider("codex");
        descriptor.ready = false;
        descriptor.blocker = Some("runtime_unavailable".into());
        let calls = Calls::default();
        let s = f
            .service(managed_port_with_backends(
                harnesses::open(&f.data).unwrap(),
                vec![backend(probe(descriptor), &calls)],
            ))
            .await;
        let http = f.http(&s).await;
        if mode != "full_access" {
            http.mode(mode).await;
        }
        let pump = start(&s);
        f.wait(&key, state).await;
        stop(pump).await;
        let row = &http.get().await["workers"][0];
        assert_eq!(row["error_code"], blocker);
        assert_eq!(row["permission_mode"], mode);
        assert_eq!(
            row["selection"],
            json!({"agent_id":"codex","model":null,"source":"slice","frozen":true})
        );
        assert!(calls.lock().unwrap().is_empty());
    }
}
