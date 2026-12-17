//! Parameterized Host Worker service, real SQLite + Git, isolated mock peers.
//! The subprocess SIGKILL is genuine. This is deliberately not a claim that
//! the managed binaries or the production systemd backend have passed.
#![allow(dead_code, unused_imports)]
#[path = "../src/agents/mod.rs"]
mod agents;
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[path = "../src/worker_execution/dispatch.rs"]
mod dispatch;
#[path = "../src/harnesses/mod.rs"]
mod harnesses;
#[path = "../src/missions/integration/mod.rs"]
mod integration;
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
#[path = "../src/workers/chat/mod.rs"]
mod worker_chat;
#[path = "../src/worker_execution/mod.rs"]
mod worker_execution;
mod worker_execution_fixtures;
mod worker_native_resume_fixtures;
mod worker_restricted_fixtures;
#[path = "../src/worker_runtime_contract.rs"]
mod worker_runtime_contract;

use axum::{
    ServiceExt,
    body::{Body, to_bytes},
    http::Request,
};
use builds::db;
use harnesses::catalog;
use mission_diff_fixtures::{BUILD, MISSION, git};
use rusqlite::{Connection, params};
use sakti_runtime_contract::{DispatchState, RunErrorCode as Code, RunFailure};
use serde_json::{Value, json};
use std::os::unix::fs::DirBuilderExt;
use std::{fs, future::poll_fn, path::PathBuf, process::Stdio, sync::Arc, time::Duration};
use worker_execution::{Service, WorkerEvent, WorkerPort, WorkerRun, restricted};
use worker_execution_fixtures::{Case, id, start, stop, wait};
use worker_native_resume_fixtures::{open, provision_vibe};

const NATIVE: &str = include_str!("../sql/migrations/015-native-resume.sql");

async fn page(f: &Case) -> Value {
    async fn get<S: ServiceExt<Request<Body>>>(
        mut app: S,
        req: Request<Body>,
    ) -> Result<S::Response, S::Error> {
        poll_fn(|cx| app.poll_ready(cx)).await?;
        app.call(req).await
    }
    let req = Request::builder()
        .uri(format!("/v1/missions/{MISSION}/work-slices/api/chat"))
        .body(Body::empty())
        .unwrap();
    let res = get(worker_chat::router(f.data.clone()), req).await.unwrap();
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(res.headers()["cache-control"], "no-store");
    let raw = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    serde_json::from_slice(&raw).unwrap()
}

async fn seed(agent: &str, mode: &str, native: bool) -> (Case, String) {
    let config = json!({"agent_id":agent, "model":"large", "options":{}});
    let f = Case::assigned(&["api"], &[("api", config)], true);
    if agent == "mistral-vibe" {
        provision_vibe(&f);
    }
    let a = f.reserve("api");
    let s = f.service(Arc::new(|_, _, _| panic!("no seed launch")));
    let c = f.db();
    for ddl in [
        worker_execution::restricted::SCHEMA,
        include_str!("../sql/migrations/012-selection.sql"),
        worker_chat::SCHEMA,
        include_str!("../sql/migrations/014-recovery.sql"),
        "PRAGMA user_version=14;",
    ] {
        c.execute_batch(ddl).unwrap();
    }
    if native {
        c.execute_batch(NATIVE).unwrap();
        c.execute_batch(include_str!(
            "../sql/migrations/startup-worker-model-dispatch.sql"
        ))
        .unwrap();
        c.pragma_update(None, "user_version", 15).unwrap();
    }
    s.resume(MISSION, &id()).await.unwrap();
    c.execute("INSERT INTO worker_modes VALUES(?,?)", [BUILD, mode])
        .unwrap();
    (f, a)
}

#[tokio::test]
async fn changing_models_reuses_the_session_and_runtime_handoff_opens_a_new_one() {
    for (agent, option, expected) in [
        ("codex", "reasoning_effort", "thread/resume"),
        ("pi", "thought_level", "new_session"),
    ] {
        let (f, attempt) = seed("codex", "full_access", true).await;
        crash(&f, true).await;
        queue(&f, &attempt);
        let choice = json!({"profile_id":null,"configuration":{
            "agent_id":agent,"model":"another-model","options":{(option):"low"}
        }});
        f.db()
            .execute(
                "INSERT INTO worker_message_models SELECT seq,?1,?1 FROM worker_chat_messages",
                [choice.to_string()],
            )
            .unwrap();
        let scenario = if agent == "codex" {
            "model switch"
        } else {
            "runtime handoff"
        };
        let second = open(f.data.clone(), scenario, true);
        resume(&second, &f).await;
        let pump = start(&second);
        wait(|| f.count("worker_runs WHERE reaped=1") == 2).await;
        stop(pump).await;
        assert_eq!(
            f.count("worker_native_boundaries"),
            2,
            "{scenario}: {}",
            page(&f).await
        );
        let reply = &page(&f).await["replies"][1];
        assert_eq!(reply["model_change"]["to"], choice);
        assert_eq!(
            reply["model_change"]["from"]["configuration"]["agent_id"],
            "codex"
        );
        let trace = fs::read_to_string(f.data.join("trace")).unwrap();
        assert_eq!(trace.lines().next(), Some(expected));
        assert_eq!(f.count("worker_runs WHERE reaped=0"), 0);
    }
}

fn chat(c: &Connection) {
    c.execute(
        "INSERT INTO worker_chat_attempts(attempt_id,state)
               SELECT attempt_id,'open' FROM lifecycle_current_workers",
        [],
    )
    .unwrap();
}

#[tokio::test]
async fn a_manually_stopped_native_turn_can_hand_off_without_replaying() {
    let (f, attempt) = seed("codex", "full_access", true).await;
    let first = open(f.data.clone(), "manual stop", true);
    chat(&f.db());
    f.release_gate();
    let http = f.http(&first).await;
    let pump = start(&first);
    wait(|| f.count("worker_runs WHERE dispatch='dispatched' AND output='first'") == 1).await;
    assert_eq!(http.cmd(&attempt, "stop").await, 202);
    f.wait(&attempt, "paused").await;
    stop(pump).await;
    assert_eq!(f.count("worker_stop_boundaries"), 1, "{}", page(&f).await);
    assert_eq!(f.count("worker_leader_notices"), 0);
    assert_eq!(page(&f).await["replies"][0]["error_code"], "user_cancelled");

    queue(&f, &attempt);
    let choice = json!({"profile_id":null,"configuration":{
        "agent_id":"pi","model":"another-model","options":{"thought_level":"low"}
    }});
    f.db()
        .execute(
            "INSERT INTO worker_message_models SELECT seq,?1,?1 FROM worker_chat_messages",
            [choice.to_string()],
        )
        .unwrap();
    let second = open(f.data.clone(), "stopped handoff", true);
    resume(&second, &f).await;
    assert!(page(&f).await["user_control"]["can_resume"] == true);
    assert_eq!(f.http(&second).await.cmd(&attempt, "resume").await, 202);
    let pump = start(&second);
    wait(|| f.count("worker_runs WHERE reaped=1") == 2).await;
    stop(pump).await;
    let transcript = page(&f).await;
    assert_eq!(transcript["replies"][0]["text"], "first");
    assert_eq!(transcript["replies"][1]["model_change"]["to"], choice);
    assert_eq!(transcript["messages"][0]["status"], "replied");
}

fn queue(f: &Case, a: &str) {
    let c = f.db();
    c.execute(
        "INSERT INTO worker_chat_messages(attempt_id,request_id,text,status)
               VALUES(?,?,'second','queued')",
        [a, &id()],
    )
    .unwrap();
    c.execute(
        "UPDATE lifecycle_state SET resume_required=1,version=version+1",
        [],
    )
    .unwrap();
    fs::write(f.data.join("trace"), "").unwrap();
}

#[tokio::test]
#[ignore = "subprocess entry point, invoked only by the restart matrix"]
async fn first_host() {
    let root = PathBuf::from(std::env::var_os("SAKTI_TEST_NATIVE_ROOT").unwrap());
    let scenario = std::env::var("SAKTI_TEST_NATIVE_SCENARIO").unwrap_or_else(|_| "initial".into());
    let s = open(
        root.clone(),
        &scenario,
        std::env::var_os("SAKTI_TEST_LEGACY").is_none(),
    );
    if scenario == "initial" {
        chat(&Connection::open(root.join("host.sqlite3")).unwrap());
    }
    let (_keep, rx) = tokio::sync::watch::channel(false);
    s.run_pending(rx).await.unwrap();
    panic!("parent did not terminate the first service");
}

async fn timeout_after_commit() -> (Case, String, String) {
    let (f, attempt) = seed("pi", "full_access", true).await;
    f.db()
        .execute_batch(worker_execution::native_resume::TIMEOUT_SCHEMA)
        .unwrap();
    let cwd = f.path(&attempt);
    let base = git(&cwd, &["rev-parse", "HEAD"]);
    let mut first = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "first_host", "--ignored"])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("SAKTI_TEST_NATIVE_ROOT", &f.data)
        .env("SAKTI_TEST_NATIVE_SCENARIO", "committed timeout")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait(|| {
        assert!(
            first.try_wait().unwrap().is_none(),
            "initial Worker Host exited"
        );
        f.count("worker_runs WHERE reaped=1") == 1
    })
    .await;
    assert_eq!(
        f.count("worker_runs WHERE error_code='runtime_timeout' AND reaped=1"),
        1
    );
    let commit = git(&cwd, &["rev-parse", "HEAD"]);
    assert_ne!(commit, base);
    first.kill().await.unwrap();
    assert_eq!(f.count("lifecycle_completed_attempts"), 0);
    assert_eq!(f.count("worker_native_timeout_recoveries"), 1);
    f.db()
        .execute(
            "UPDATE lifecycle_state SET resume_required=1,version=version+1",
            [],
        )
        .unwrap();
    fs::write(f.data.join("trace"), "").unwrap();
    (f, attempt, commit)
}

#[tokio::test]
async fn resume_all_keeps_a_timed_out_pi_commit_on_the_same_session() {
    let (f, attempt, commit) = timeout_after_commit().await;
    let cwd = f.path(&attempt);
    f.db().execute_batch(integration::SCHEMA).unwrap();
    let second = open(f.data.clone(), "recover timeout", true);
    let pump = start(&second);
    assert_eq!(f.count("worker_runs"), 1);
    resume(&second, &f).await;
    wait(|| {
        assert!(!pump.1.is_finished(), "resumed Worker pump exited");
        f.count("worker_runs WHERE reaped=1") == 2
    })
    .await;
    assert_eq!(
        f.count("worker_runs WHERE error_code IS NOT NULL AND reaped=1"),
        1
    );
    assert_eq!(f.count("lifecycle_completed_attempts"), 1);
    stop(pump).await;
    assert_eq!(git(&cwd, &["rev-parse", "HEAD"]), commit);
    assert_eq!(
        fs::read_to_string(f.data.join("trace")).unwrap(),
        "switch_session\nprompt\n"
    );
    assert_eq!(f.count("worker_native_dispatches"), 2);
    assert_eq!(
        f.count("worker_native_dispatches WHERE origin='native_resume'"),
        1
    );
    let oid: String = f
        .db()
        .query_row(
            "SELECT result_commit FROM lifecycle_completed_attempts WHERE attempt_id=?",
            [&attempt],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(oid, commit);
    let integration =
        integration::open(f.data.clone(), Arc::new(|_, _| Box::pin(async { Ok(()) }))).unwrap();
    let (stop, signal) = tokio::sync::watch::channel(false);
    let integration = tokio::spawn(async move { integration.run_pending(signal).await });
    wait(|| {
        assert!(!integration.is_finished(), "integration pump exited");
        f.count("lifecycle_integrations") == 1
    })
    .await;
    stop.send_replace(true);
    integration.await.unwrap().unwrap();
    assert_eq!(f.count("lifecycle_integrations"), 1);
    assert_eq!(git(&f.tree, &["rev-parse", "HEAD"]), commit);
}

#[tokio::test]
async fn timed_out_pi_resume_rejects_changed_commit_dirty_tree_and_missing_session() {
    for (change, expected) in [
        ("advanced", "worktree_changed"),
        ("dirty", "dirty_worktree"),
        ("missing", "policy_unsupported"),
        ("scope", "reap_unconfirmed"),
    ] {
        let (f, attempt, _) = timeout_after_commit().await;
        let cwd = f.path(&attempt);
        match change {
            "advanced" => {
                git(&cwd, &["commit", "--allow-empty", "-qm", "External change"]);
            }
            "dirty" => fs::write(cwd.join("untracked"), "uncommitted").unwrap(),
            "missing" => {
                fs::remove_file(f.data.join("worker-native").join(&attempt).join("session"))
                    .unwrap()
            }
            "scope" => {
                let operation: String = f
                    .db()
                    .query_row(
                        "SELECT operation_id FROM worker_native_timeout_recoveries",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                fs::write(f.data.join(operation), "live").unwrap();
            }
            _ => unreachable!(),
        }
        let second = open(f.data.clone(), "recover timeout", true);
        let pump = start(&second);
        resume(&second, &f).await;
        wait(|| {
            f.count(&format!(
                "worker_runs WHERE reaped=1 AND error_code='{expected}'"
            )) == 1
        })
        .await;
        stop(pump).await;
        assert_eq!(f.count("lifecycle_completed_attempts"), 0);
        assert_eq!(f.count("worker_native_dispatches"), 1);
        assert!(fs::read(f.data.join("trace")).unwrap().is_empty());
    }
}

async fn crash(f: &Case, native: bool) {
    let mut cmd = tokio::process::Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", "first_host", "--ignored", "--nocapture"])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("SAKTI_TEST_NATIVE_ROOT", &f.data)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    if !native {
        cmd.env("SAKTI_TEST_LEGACY", "1");
    }
    let mut host = cmd.spawn().unwrap();
    wait(|| {
        assert!(host.try_wait().unwrap().is_none());
        f.count(
            "worker_runs WHERE dispatch='dispatched' AND output='first'
                 AND error_code IS NULL AND reaped=1",
        ) == 1
    })
    .await;
    host.kill().await.unwrap();
    if native {
        assert_eq!(f.count("worker_native_boundaries"), 1);
    } else {
        // This is a populated v14, not an empty approximation of legacy data.
        f.db().execute_batch(NATIVE).unwrap();
        f.db().pragma_update(None, "user_version", 15).unwrap();
        assert_eq!(f.count("worker_native_dispatches"), 0);
    }
    let old = page(f).await;
    assert_eq!(old["replies"][0]["text"], "first");
    assert!(old["replies"][0].get("context_origin").is_none());
}

async fn resume(s: &Service, f: &Case) {
    let request = id();
    s.resume(MISSION, &request).await.unwrap();
    s.resume(MISSION, &request).await.unwrap();
    assert_eq!(f.count("worker_runs WHERE reaped=0"), 0);
    assert_eq!(fs::read(f.data.join("trace")).unwrap(), b"");
    f.release_gate();
}

async fn exercise(row: &Value) {
    let agent = row["adapter"].as_str().unwrap();
    let scenario = row["resume"].as_str().unwrap();
    let native = scenario != "legacy";
    let (f, a) = seed(agent, "full_access", native).await;
    let cwd = f.path(&a);
    let stamp = builds::git::stamp(&cwd).unwrap();
    crash(&f, native).await;
    queue(&f, &a);
    let c = f.db();
    let op: String = c
        .query_row("SELECT operation_id FROM worker_runs", [], |r| r.get(0))
        .unwrap();
    let receipt = f.data.join(&op);
    match row["prior_scope"].as_str().unwrap() {
        "populated" => fs::write(&receipt, b"live").unwrap(),
        "absent" => fs::remove_file(&receipt).unwrap(),
        "unknown" => fs::write(&receipt, b"invalid").unwrap(),
        "empty" => assert_eq!(fs::read(&receipt).unwrap(), b"gone"),
        "no receipt and no native binding" => assert!(!receipt.exists()),
        _ => unreachable!(),
    }
    let uncertain = row["case"] == "prior dispatch uncertain";
    if uncertain {
        // Crash cut after handing the operation to the port, before prompt ack.
        c.execute_batch(
            "UPDATE lifecycle_worker_attempts SET state='running',version=version+1;
                         UPDATE worker_control SET safe=0;",
        )
        .unwrap();
        let unknown = id();
        c.execute(
            "INSERT INTO worker_runs(operation_id,attempt_id,generation,dispatch)
                   SELECT ?,attempt_id,version,'unknown' FROM lifecycle_worker_attempts",
            [&unknown],
        )
        .unwrap();
        c.execute(
            "UPDATE worker_chat_messages SET operation_id=?,status='dispatching'",
            [&unknown],
        )
        .unwrap();
    } else if matches!(scenario, "definitive missing" | "duplicate missing") {
        fs::remove_file(f.data.join("worker-native").join(&a).join("session")).unwrap();
    } else if scenario == "changed install" {
        fs::write(f.data.join("changed"), "").unwrap();
    }
    if scenario == "replaced store" {
        let dir = f.data.join("worker-native").join(&a);
        let previous = dir.with_extension("old");
        fs::rename(&dir, &previous).unwrap();
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        fs::rename(previous.join("session"), dir.join("session")).unwrap();
    }
    let second = open(f.data.clone(), scenario, native);
    let pump = start(&second);
    resume(&second, &f).await;
    if uncertain {
        assert_eq!(f.count("worker_chat_messages WHERE status='uncertain'"), 1);
        assert_eq!(f.count("worker_control WHERE safe=0"), 1);
    } else {
        wait(|| f.count("worker_runs WHERE reaped=1") == 2).await;
    }
    stop(pump).await;
    let calls = fs::read_to_string(f.data.join("trace")).unwrap();
    assert_eq!(
        json!(calls.lines().collect::<Vec<_>>()),
        row["rpc"],
        "{row}"
    );
    let routes = fs::read_to_string(f.data.join("routes")).unwrap();
    let expected = if !native {
        "legacy\nlegacy\n"
    } else if calls.is_empty() && !matches!(scenario, "foreign operation" | "group fallback") {
        "native\n"
    } else {
        "native\nnative\n"
    };
    assert_eq!(routes, expected, "{scenario}");
    let snapshot = page(&f).await;
    let replies = snapshot["replies"].as_array().unwrap();
    assert_eq!(replies.len(), 2);
    assert_eq!(snapshot["attempt_id"], a);
    assert_eq!(builds::git::stamp(&cwd).unwrap(), stamp);
    assert_eq!(git(&cwd, &["rev-parse", "HEAD"]), f.base);
    assert!(replies[0].get("context_origin").is_none());
    assert_eq!(replies[1]["context_origin"], row["context_origin"]);
    let success = scenario == "legacy" || !row["context_origin"].is_null();
    assert_eq!(
        f.count("worker_chat_messages WHERE status='replied'"),
        i64::from(success)
    );
    if success {
        assert_eq!(replies[1]["text"], "second reply");
    } else {
        assert_eq!(f.count("worker_runs WHERE dispatch='dispatched'"), 1);
    }
    if matches!(
        row["prior_scope"].as_str(),
        Some("absent" | "unknown" | "populated")
    ) {
        assert_eq!(replies[1]["error_code"], "reap_unconfirmed");
    }
    assert_eq!(
        f.count("worker_native_missing"),
        i64::from(matches!(
            scenario,
            "definitive missing" | "duplicate missing"
        ))
    );
    if native {
        assert_eq!(f.count("worker_native_boundaries"), 1 + i64::from(success));
        let first: String = c
            .query_row(
                "SELECT native_id FROM worker_native_dispatches
                                         WHERE operation_id=?",
                [&op],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!snapshot.to_string().contains(&first));
        if success {
            let last: String = c
                .query_row(
                    "SELECT native_id FROM worker_native_dispatches
                                            WHERE previous_operation=?",
                    [&op],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(first == last, scenario == "matched idle thread");
            assert!(!snapshot.to_string().contains(&last));
        }
    }
    assert!(!snapshot.to_string().contains("old-output-never-append"));
    assert_eq!(f.count("worker_action_receipts"), 0);
    assert_eq!(f.count("pragma_foreign_key_check"), 0);
}

#[tokio::test]
async fn worker_service_crash_restart_frozen_matrix() {
    let rows: Vec<Value> = serde_json::from_str(include_str!(
        "../../../tests/fixtures/protocol/worker-native-resume/cases.json"
    ))
    .unwrap();
    assert_eq!(rows.len(), 28);
    for row in rows {
        exercise(&row).await;
    }
}

#[tokio::test]
async fn missing_or_ambiguous_receipt_changed_install_busy_policy_and_replay() {
    for (scope, scenario, rpc) in [
        ("absent", "blocked", json!([])),
        ("unknown", "blocked", json!([])),
        ("empty", "changed install", json!([])),
        ("empty", "missing registration", json!([])),
        ("empty", "no verifier", json!([])),
        ("empty", "provider unready", json!([])),
        ("empty", "changed policy", json!([])),
        ("empty", "replaced store", json!([])),
        ("empty", "foreign operation", json!([])),
        ("empty", "group fallback", json!([])),
        ("empty", "ambiguous store", json!([])),
        ("empty", "false missing", json!(["session/resume"])),
        ("empty", "duplicate missing", json!(["session/resume"])),
        ("empty", "drift after ready", json!(["session/resume"])),
        ("empty", "busy", json!(["session/resume"])),
        ("empty", "policy", json!(["session/resume"])),
        ("empty", "historical permission", json!(["session/resume"])),
    ] {
        exercise(
            &json!({"adapter":"antigravity", "prior_scope":scope, "resume":scenario,
                        "case":scenario, "rpc":rpc, "context_origin":null}),
        )
        .await;
    }
}

#[tokio::test]
async fn pi_new_bridge_and_fresh_decision_on_the_same_action() {
    for mode in ["ask_for_approval", "accept_edits"] {
        let (f, attempt) = seed("pi", mode, true).await;
        let mut previous = String::new();
        for (scenario, answer) in [("initial", "allow"), ("matched idle thread", "deny")] {
            let s = open(f.data.clone(), scenario, true);
            if scenario == "initial" {
                chat(&f.db());
            } else {
                resume(&s, &f).await;
            }
            let http = f.http(&s).await;
            let pump = start(&s);
            let permission = worker_restricted_fixtures::pending(&http).await;
            assert_ne!(previous, permission);
            previous.clone_from(&permission);
            let route = format!("{attempt}/permissions/{permission}");
            let payload = json!({"request_id":id(),"decision":answer});
            assert_eq!(http.post(&route, payload.clone()).await, 202);
            assert_eq!(http.post(&route, payload).await, 200);
            f.wait(&attempt, "prepared").await;
            stop(pump).await;
            if scenario == "initial" {
                queue(&f, &attempt);
            }
        }
        assert_eq!(f.count("worker_action_receipts WHERE decision='allow'"), 1);
        assert_eq!(f.count("worker_action_receipts WHERE decision='deny'"), 1);
        assert_eq!(
            f.count("(SELECT DISTINCT context_sha256 FROM worker_action_receipts)"),
            2
        );
        assert_eq!(
            fs::read_to_string(f.data.join("allowed"))
                .unwrap()
                .lines()
                .count(),
            1
        );
        assert_eq!(f.count("worker_native_boundaries"), 2);
    }
}

#[tokio::test]
async fn a_dispatched_turn_needs_positive_reap_and_git_before_reuse() {
    for (scenario, error) in [
        ("no cleanup", "reap_unconfirmed"),
        ("dirty worktree", "dirty_worktree"),
        ("uncertain send", "runtime_timeout"),
        ("session changed", "policy_unsupported"),
    ] {
        let (f, a) = seed("codex", "full_access", true).await;
        crash(&f, true).await;
        queue(&f, &a);
        let second = open(f.data.clone(), scenario, true);
        resume(&second, &f).await;
        let pump = start(&second);
        wait(|| f.count("worker_runs WHERE error_code IS NOT NULL") == 1).await;
        stop(pump).await;
        let snapshot = page(&f).await;
        assert_eq!(snapshot["replies"][1]["error_code"], error, "{scenario}");
        assert_eq!(snapshot["replies"][1]["context_origin"], "native_resume");
        assert_eq!(f.count("worker_native_dispatches"), 2);
        assert_eq!(f.count("worker_native_boundaries"), 1);
        assert_eq!(f.count("worker_control WHERE safe=0"), 1);
        assert_eq!(f.count("worker_chat_messages WHERE status='replied'"), 0);
        assert_eq!(
            f.count("worker_runs WHERE reaped=0"),
            i64::from(scenario == "no cleanup")
        );
        assert_eq!(
            fs::read_to_string(f.data.join("trace")).unwrap(),
            "thread/resume\nturn/start\n"
        );
    }
}

#[tokio::test]
async fn unavailable_or_wrong_mode_without_a_binding_stays_legacy() {
    for scenario in ["missing registration", "no verifier", "wrong mode"] {
        let (f, _) = seed("pi", "full_access", true).await;
        let s = open(f.data.clone(), scenario, true);
        chat(&f.db());
        let pump = start(&s);
        wait(|| f.count("worker_runs WHERE reaped=1") == 1).await;
        stop(pump).await;
        assert_eq!(
            f.count("worker_runs WHERE output='first' AND error_code IS NULL"),
            1
        );
        assert_eq!(f.count("worker_native_dispatches"), 0);
        assert_eq!(
            fs::read_to_string(f.data.join("routes")).unwrap(),
            "legacy\n"
        );
        assert!(!f.data.join("worker-native").exists());
    }
}

#[tokio::test]
async fn conflicting_registration_is_rejected_before_launch() {
    let (f, _) = seed("pi", "full_access", true).await;
    let h = harnesses::open(&f.data).unwrap();
    let entry = worker_native_resume_fixtures::full("pi");
    assert!(dispatch::ports(h, vec![], vec![entry, entry]).is_err());
    assert_eq!(f.count("worker_runs"), 0);
}

#[tokio::test]
async fn native_history_is_explicit_bounded_and_not_inherited() {
    use worker_execution::{CompletedChatTurn, FollowUp};
    let (f, _) = seed("pi", "full_access", false).await;
    let s = f.service(Arc::new(|mut run, _, _| {
        Box::pin(async move {
            let base = r#"task {"slice":"api"}"#.to_owned();
            let turn = CompletedChatTurn {
                user: None,
                assistant: "private first".into(),
            };
            let render = |run: &WorkerRun, prior| run.prompt_with_native(base.clone(), prior);
            assert_eq!(render(&run, None).unwrap(), base);
            assert!(render(&run, Some(vec![turn.clone()])).is_err());
            run.follow_up = Some(FollowUp {
                message_sequence: 4,
                text: "only current".into(),
                prior: vec![turn.clone()],
            });
            let restored = render(&run, None).unwrap();
            assert!(restored.contains("only current"));
            assert!(!restored.contains("private first") && !restored.contains("prior"));
            let replacement = render(&run, Some(vec![turn])).unwrap();
            assert_eq!(replacement.matches("private first").count(), 1);
            assert_eq!(run.prompt_with_chat(base.clone()).unwrap(), replacement);
            assert!(render(&run, Some(vec![])).is_err());
            let giant = CompletedChatTurn {
                user: None,
                assistant: "\n".repeat(13 * 1024),
            };
            assert!(render(&run, Some(vec![giant])).is_err());
            assert!(
                run.prompt_with_native(format!("{}{{}}", "a".repeat(256 * 1024)), None)
                    .is_err()
            );
            fs::write(run.data_root.join("rendered"), "").unwrap();
            Err(RunFailure {
                code: Code::Cancelled,
                dispatch: DispatchState::NotDispatched,
            })
        })
    }));
    let pump = start(&s);
    wait(|| f.data.join("rendered").exists()).await;
    stop(pump).await;
}
