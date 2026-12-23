//! Build Worker boundary: real scheduler, Git, scoped VM/helper, SQLite and HTTP.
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
#[path = "../src/workers/codemode.rs"]
mod worker_codemode;
#[path = "../src/ws/mod.rs"]
mod ws;
use harnesses::{
    WorkerSignal, catalog,
    toolkits::{
        self,
        codemode::{
            approvals,
            port::{CodemodePortConfig, fixture_call},
        },
    },
};
use mission_diff_fixtures::{BUILD, MISSION, git};
use reylo::sqlx;
use sakti_runtime_contract::{
    DispatchState, RunErrorCode, RunEvent, RunFailure, RunPort, RunPurpose, RunRequest,
};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::oneshot,
    time::{sleep, timeout},
};
use worker_execution::{Service, SlotController};
use worker_execution_fixtures::{Case, id, start, stop, wait_async};

fn helper() -> PathBuf {
    if let Some(bin) = std::env::var_os("SAKTI_CODEMODE_HELPER_BIN") {
        return PathBuf::from(bin)
            .canonicalize()
            .expect("invalid SAKTI_CODEMODE_HELPER_BIN");
    }
    let exe = std::env::current_exe().unwrap();
    let candidates = [
        exe.parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("sakti-codemode-helper"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/sakti-codemode-helper"),
    ];
    candidates
        .into_iter()
        .find_map(|p| p.canonicalize().ok())
        .expect("build sakti-codemode-helper first (or set SAKTI_CODEMODE_HELPER_BIN)")
}
const JS: &str = r#"
const refused = async f => {try {const r=await f(); return !!r?.error || r?.code==="precondition_failed";}catch {return true;}};
if (/\bproject\??\s*:/.test(await api("read"))) throw Error("single-worktree declaration widened");
if (!(await api("script.manage")).includes("script.manage")) throw Error("missing script binding");
if ((await read({path:EXTERNAL})).content!=="external-ok") throw Error("external read");
if (typeof globalThis.subagent !== "undefined" || typeof globalThis.spawn_agent !== "undefined" || typeof globalThis.tools !== "undefined") throw Error("delegation");
for (const p of [SECRET, HOSTDB]) if (!await refused(()=>read({path:p}))) throw Error("sensitive read");
if (!JSON.stringify(await skill.read({name:"wave4-skill"})).includes("worker-skill-proof")) throw Error("enabled skill");
if (!await refused(()=>skill.read({name:"not-enabled-wave4"}))) throw Error("unapproved skill");
const scripts=await script.manage({action:"status"});
if (!Array.isArray(scripts.projects) || scripts.projects.length!==1 || !Array.isArray(scripts.runs)) throw Error("project script scope");
if (!await refused(()=>script.manage({action:"bogus"}))) throw Error("invalid script action");
if (!await refused(()=>worker.complete({report:" "}))) throw Error("invalid completion");
if (!(await worker.update_todos({todos:[{text:"test",done:true}]})).updated) throw Error("todo");
if (!(await worker.message_leader({kind:"progress",text:"exercising slice"})).queued) throw Error("message");
if (!await refused(()=>write({path:EXTERNAL,content:"unsafe"}))) throw Error("external write");
if (!await refused(()=>write({path:".git/config",content:"unsafe"}))) throw Error(".git write");
await write({path:"tracked",content:"changed by worker\n"});
if (!(await worker.complete({report:"exact worker report"})).recorded) throw Error("no completion");
if (!await refused(()=>worker.complete({report:"replacement"}))) throw Error("duplicate report");
return "wave4-worker-ok";
"#;

type Factory =
    Arc<dyn Fn(&harnesses::Harnesses, &RunRequest, CodemodePortConfig) -> RunPort + Send + Sync>;

fn controlled(script: String, allow_interrupt: bool, expected: &'static str) -> Factory {
    Arc::new(move |host, req, config| {
        assert_eq!(req.selection.configuration.agent_id, expected);
        assert_eq!(req.purpose, RunPurpose::Worker);
        assert_eq!(
            req.cwd,
            req.data_dir.join(format!("worker-{}", req.attempt_id))
        );
        assert_eq!(req.cwd.metadata().unwrap().mode() & 0o777, 0o700);
        assert_eq!(fs::read_dir(&req.cwd).unwrap().count(), 0);
        let config = Mutex::new(Some(config));
        let host = host.clone();
        let script = script.clone();
        let channel = toolkits::WORKER_BINDING.with(Clone::clone);
        Arc::new(move |request, events, stop| {
            let (host, script, channel) = (host.clone(), script.clone(), channel.clone());
            let cfg = config.lock().unwrap().take().unwrap();
            Box::pin(async move {
                let mut peer = tokio::process::Command::new("sleep")
                    .arg("90")
                    .process_group(0)
                    .kill_on_drop(true)
                    .spawn()
                    .unwrap();
                let (tx, rx) = oneshot::channel();
                channel
                    .events
                    .send(WorkerSignal::Launched(peer.id().unwrap(), tx))
                    .await
                    .unwrap();
                rx.await.unwrap();
                let (tx, rx) = oneshot::channel();
                channel
                    .events
                    .send(WorkerSignal::Dispatch(tx))
                    .await
                    .unwrap();
                rx.await.unwrap();
                events
                    .send(RunEvent::TextDelta("live model delta".into()))
                    .await
                    .unwrap();
                let out = toolkits::WORKER_BINDING
                    .scope(channel, fixture_call(&host, &request, cfg, &script))
                    .await;
                peer.kill().await.unwrap();
                peer.wait().await.unwrap();
                if *stop.borrow()
                    || (allow_interrupt && out["structuredContent"]["status"] != "completed")
                {
                    return Err(RunFailure {
                        code: RunErrorCode::Cancelled,
                        dispatch: DispatchState::Dispatched,
                    });
                }
                assert_eq!(out["structuredContent"]["status"], "completed", "{out}");
                assert!(
                    out["content"][0]["text"]
                        .as_str()
                        .unwrap()
                        .contains("wave4-worker-ok"),
                    "{out}"
                );
                Ok(sakti_runtime_contract::RunCompletion {
                    provider_session_id: None,
                })
            })
        })
    })
}

async fn service(f: &Case, factory: Factory) -> Service {
    let mut c = f.conn().await;
    sqlx::raw_sql(include_str!("fixtures/schema/lifecycle.sql"))
        .execute(&mut c)
        .await
        .unwrap();
    sqlx::raw_sql(worker_execution::SCHEMA)
        .execute(&mut c)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("fixtures/schema/permissions.sql"))
        .execute(&mut c)
        .await
        .unwrap();
    for schema in [
        include_str!("fixtures/schema/project-onboarding.sql"),
        include_str!("fixtures/schema/managed-skills.sql"),
        include_str!("fixtures/schema/agent-enablement.sql"),
        include_str!("fixtures/schema/toolkit-lifecycle.sql"),
        include_str!("fixtures/schema/worker-activity.sql"),
    ] {
        sqlx::raw_sql(schema).execute(&mut c).await.unwrap();
    }
    let skill = id();
    let dir = f.data.join("skills").join(&skill);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        "---\nname: wave4-skill\ndescription: Wave four test.\n---\nworker-skill-proof",
    )
    .unwrap();
    sqlx::query("INSERT INTO managed_skills VALUES(?,'fixture/repo','wave4-skill','Wave 4',1)")
        .bind(&skill)
        .execute(&mut c)
        .await
        .unwrap();
    db::activity::install_sqlx(&mut c).await.unwrap();
    db::codemode::install_sqlx(&mut c).await.unwrap();
    let slots = Arc::new(SlotController::default());
    harnesses::recover_owned_scopes(&f.data).unwrap();
    let host = harnesses::open(&f.data).unwrap();
    worker_execution::open_with_slots(
        f.data.clone(),
        worker_codemode::fixture_port(host, slots.clone(), ws::WsHub::new(), helper(), factory),
        slots,
    )
    .unwrap()
}
async fn approval_endpoint(f: &Case) -> (String, tokio::task::JoinHandle<()>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}{}",
        l.local_addr().unwrap(),
        sakti_protocol::CODEMODE_APPROVALS_PATH
    );
    let r = approvals::router(f.data.clone());
    (
        url,
        tokio::spawn(async move { axum::serve(l, r).await.unwrap() }),
    )
}
async fn approve(f: &Case, url: &str) -> usize {
    let db = f.db().await;
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT approval_id FROM codemode_pending_approvals WHERE status='pending'",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    let c = reqwest::Client::builder().no_proxy().build().unwrap();
    for id in &ids {
        let response = c
            .post(format!("{url}/{id}"))
            .header("content-type", "application/json")
            .body(r#"{"decision":"approve_once"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{id}");
    }
    ids.len()
}
fn config(agent: &str) -> Value {
    json!({"agent_id":agent,"model":"large","options":{}})
}
fn python_fixture(source: &str) -> String {
    let py = std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
        .map(|d| d.join("python3"))
        .find(|p| p.is_file())
        .expect("python3 on PATH")
        .canonicalize()
        .expect("canonical python3");
    let body = source
        .strip_prefix("#!/usr/bin/env python3\n")
        .unwrap_or(source);
    format!("#!{}\n{body}", py.display())
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "private, credential-free child of wire_matrix; never use ambient providers"]
async fn worker_wire_child() {
    let bin = PathBuf::from(
        std::env::var_os("SAKTI_WORKER_WIRE_FIXTURES").expect("run three_worker_wires_three_modes"),
    );
    assert_eq!(
        std::env::var_os("SAKTI_PI_BIN"),
        Some(bin.join("pi").into_os_string())
    );
    for agent in ["pi", "codex", "mistral-vibe"] {
        for mode in ["ask_for_approval", "accept_edits", "full_access"] {
            let model = match agent {
                "pi" => "fixture/large",
                "codex" => "gpt-6-luna",
                _ => "large",
            };
            let options = if agent == "pi" {
                json!({"thought_level":"low"})
            } else {
                json!({})
            };
            let f = Case::assigned(
                &["api"],
                &[(
                    "api",
                    json!({"agent_id":agent,"model":model,"options":options}),
                )],
                true,
            )
            .await;
            let a = f.reserve("api").await;
            let external = f.data.parent().unwrap().join("extern.txt");
            fs::write(&external, "external-ok").unwrap();
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/nonexistent"));
            let script = JS
                .replace("EXTERNAL", &json!(external).to_string())
                .replace("SECRET", &json!(home.join(".ssh/config")).to_string())
                .replace("HOSTDB", &json!(f.data.join("host.sqlite3")).to_string());
            let program = if agent == "mistral-vibe" {
                use sha2::{Digest, Sha256};
                let dir = f.peer("unused");
                let dest = dir.join("vibe-acp");
                let fixture = python_fixture(include_str!("worker_codemode_peers/vibe.py"));
                fs::write(&dest, fixture.as_bytes()).unwrap();
                let active = f.data.join("harnesses/mistral-vibe/active.json");
                let mut a: Value = serde_json::from_slice(&fs::read(&active).unwrap()).unwrap();
                a["sha256"] = json!(format!("{:x}", Sha256::digest(fixture.as_bytes())));
                fs::write(&active, a.to_string()).unwrap();
                fs::write(dest.with_extension("mode"), "worker").unwrap();
                dest
            } else {
                bin.join(agent)
            };
            fs::write(program.with_extension("js"), script).unwrap();
            let svc = service(
                &f,
                Arc::new(|host, req, cfg| {
                    toolkits::codemode::port::codemode_port(
                        host,
                        &req.attempt_id,
                        req.selection.clone(),
                        cfg,
                    )
                }),
            )
            .await;
            svc.resume(MISSION, &id()).await.unwrap();
            f.release_gate().await;
            let db = f.db().await;
            sqlx::query("INSERT OR REPLACE INTO worker_modes(build_id,mode) VALUES(?,?)")
                .bind(BUILD)
                .bind(mode)
                .execute(&db)
                .await
                .unwrap();
            let (url, server) = approval_endpoint(&f).await;
            let pump = start(&svc);
            let cards = timeout(Duration::from_secs(50), async {
                let mut n = 0;
                while f.count("worker_runs WHERE reaped=1").await == 0 {
                    n += approve(&f, &url).await;
                    sleep(Duration::from_millis(15)).await;
                }
                n
            })
            .await
            .unwrap();
            f.wait(&a, "completed").await;
            stop(pump).await;
            server.abort();
            if mode == "ask_for_approval" {
                assert!(cards > 0);
            }
            if mode == "full_access" {
                assert_eq!(cards, 0);
            }
            let w = f.path(&a);
            assert_eq!(
                fs::read_to_string(w.join("tracked")).unwrap(),
                "changed by worker\n"
            );
            assert_eq!(git(&w, &["status", "--porcelain"]), "");
            assert_ne!(git(&w, &["rev-parse", "HEAD"]), f.base);
            assert_eq!(git(&f.project, &["rev-parse", "HEAD"]), f.base);
            assert_eq!(git(&f.tree, &["rev-parse", "HEAD"]), f.base);
            assert_eq!(fs::read_to_string(&external).unwrap(), "external-ok");
            assert_eq!(f.count("toolkit_worker_reports").await, 1);
            assert_eq!(f.count("toolkit_worker_todos").await, 1);
            assert_eq!(
                f.count("toolkit_leader_turns WHERE state='queued'").await,
                1
            );
            assert_eq!(
                f.count(
                    "worker_runs WHERE reaped=1 AND dispatch='dispatched' AND output='exact worker report'"
                )
                .await,
                1
            );
        }
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_real_suspensions_admit_a_third_slice_then_all_resume() {
    let f = Case::assigned(
        &["a", "b", "c"],
        &["a", "b", "c"].map(|k| (k, config("pi"))),
        true,
    )
    .await;
    let ids = [
        f.reserve("a").await,
        f.reserve("b").await,
        f.reserve("c").await,
    ];
    let svc = service(
        &f,
        controlled(
            r#"await write({path:'tracked',content:'third can run\n'});
        await worker.complete({report:'exact worker report'}); return 'wave4-worker-ok';"#
                .into(),
            false,
            "pi",
        ),
    )
    .await;
    svc.resume(MISSION, &id()).await.unwrap();
    f.release_gate().await;
    let db = f.db().await;
    sqlx::query("INSERT OR REPLACE INTO worker_modes VALUES(?,'ask_for_approval')")
        .bind(BUILD)
        .execute(&db)
        .await
        .unwrap();
    let (url, server) = approval_endpoint(&f).await;
    let pump = start(&svc);
    wait_async(|| async {
        f.count("codemode_pending_approvals WHERE status='pending'")
            .await
            == 3
    })
    .await;
    assert_eq!(
        f.count("worker_runs WHERE dispatch='dispatched' AND reaped=0")
            .await,
        3
    );
    assert_eq!(approve(&f, &url).await, 3);
    for aid in &ids {
        f.wait(aid, "completed").await;
    }
    stop(pump).await;
    server.abort();
}
#[test]
fn antigravity_is_not_a_strict_worker_and_socket_hook_is_absent() {
    assert!(harnesses::roles::codemode_ready("antigravity").is_err());
    let leaf = ["permissions", "mjs"].join(".");
    assert!(
        !Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/harnesses/providers/pi/worker")
            .join(leaf)
            .exists()
    );
}

#[test]
fn three_worker_wires_three_modes() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().canonicalize().unwrap();
    for (name, source) in [
        ("pi", include_str!("worker_codemode_peers/pi.py")),
        ("codex", include_str!("worker_codemode_peers/codex.py")),
        ("vibe-acp", include_str!("worker_codemode_peers/vibe.py")),
    ] {
        let path = bin.join(name);
        fs::write(&path, python_fixture(source)).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(path.with_extension("mode"), "worker").unwrap();
    }
    let home = bin.join("home");
    fs::create_dir_all(home.join(".ssh")).unwrap();
    fs::write(home.join(".ssh/config"), "secret-denylist-proof").unwrap();
    let identity = bin.join("identity");
    fs::create_dir(&identity).unwrap();
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"none"}"#);
    let payload=URL_SAFE_NO_PAD.encode(br#"{"exp":4102444800,"https://api.openai.com/auth":{"chatgpt_account_id":"ws","chatgpt_user_id":"usr"}}"#);
    let jwt = format!("{header}.{payload}.sig");
    let auth = identity.join("auth.json");
    fs::write(&auth,json!({"auth_mode":"chatgpt","last_refresh":"2026-01-01T00:00:00Z","tokens":{"account_id":"ws","id_token":jwt,"access_token":jwt,"refresh_token":"x"}}).to_string()).unwrap();
    fs::set_permissions(&auth, fs::Permissions::from_mode(0o600)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin.clone())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args(["--ignored", "--exact", "worker_wire_child", "--nocapture"])
        .env("PATH", path)
        .env("HOME", &home)
        .env("CODEX_HOME", identity)
        .env("SAKTI_PI_BIN", bin.join("pi"))
        .env("SAKTI_VIBE_ACP_BIN", bin.join("vibe-acp"))
        .env("SAKTI_WORKER_WIRE_FIXTURES", &bin);
    for key in [
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "MISTRAL_API_KEY",
        "GEMINI_API_KEY",
        "OPENROUTER_API_KEY",
        "PI_CODING_AGENT_DIR",
    ] {
        cmd.env_remove(key);
    }
    assert!(
        cmd.status().unwrap().success(),
        "Worker protocol matrix failed; requires a Linux user systemd scope, cgroup v2, Git and the built helper"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn narrowing_interrupts_suspended_worker_and_rejects_stale_decision() {
    let f = Case::assigned(&["api"], &[("api", config("pi"))], true).await;
    let a = f.reserve("api").await;
    let svc = service(
        &f,
        controlled(
            r#"await script.manage({action:'status'});
        await write({path:'tracked',content:'must not run'});return 'wave4-worker-ok';"#
                .into(),
            true,
            "pi",
        ),
    )
    .await;
    svc.resume(MISSION, &id()).await.unwrap();
    f.release_gate().await;
    let db = f.db().await;
    sqlx::query("INSERT OR REPLACE INTO worker_modes VALUES(?,'accept_edits')")
        .bind(BUILD)
        .execute(&db)
        .await
        .unwrap();
    let (url, server) = approval_endpoint(&f).await;
    let http = f.http(&svc).await;
    let pump = start(&svc);
    wait_async(|| async {
        f.count("codemode_pending_approvals WHERE status='pending'")
            .await
            == 1
    })
    .await;
    let card: String = sqlx::query_scalar("SELECT approval_id FROM codemode_pending_approvals")
        .fetch_one(&db)
        .await
        .unwrap();
    http.mode("ask_for_approval").await;
    wait_async(|| async { f.count("worker_runs WHERE reaped=1").await == 1 }).await;
    let stale = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("{url}/{card}"))
        .header("content-type", "application/json")
        .body(r#"{"decision":"approve_once"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(stale.status(), 409);
    assert_eq!(
        f.count("codemode_pending_approvals WHERE status='interrupted'")
            .await,
        1
    );
    assert_eq!(f.count("toolkit_worker_reports").await, 0);
    assert_eq!(
        fs::read_to_string(f.path(&a).join("tracked")).unwrap(),
        "base\n"
    );
    stop(pump).await;
    server.abort();
}
