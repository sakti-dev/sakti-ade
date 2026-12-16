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
#[path = "../src/worker_execution/mod.rs"]
mod worker_execution;
mod worker_execution_fixtures;
#[allow(dead_code, reason = "Shared by Worker adapter tests")]
#[path = "../src/worker_runtime_contract.rs"]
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

#[tokio::test]
async fn disabled_runtime_is_rejected_before_worker_dispatch() {
    let f = Case::new(&["api"]);
    let attempt = f.reserve("api");
    let db = f.db();
    db.execute_batch(include_str!(
        "../sql/migrations/startup-agent-enablement.sql"
    ))
    .unwrap();
    db.execute("INSERT INTO agents_disabled VALUES('mistral-vibe')", [])
        .unwrap();
    drop(db);
    let service = f.service(Arc::new(|_, _, _| panic!("disabled runtime dispatched")));
    let pump = start(&service);
    f.wait(&attempt, "failed").await;
    let code: String = f
        .db()
        .query_row(
            "SELECT error_code FROM lifecycle_worker_attempts WHERE attempt_id=?",
            [&attempt],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(code, "runtime_unavailable");
    stop(pump).await;
}

#[tokio::test]
async fn siblings_do_not_prove_integration_and_rework_uses_advanced_pin() {
    let f = Case::new(&["api", "tests"]);
    let api = f.reserve("api");
    let sibling = f.reserve("tests");
    let port: WorkerPort = Arc::new(|run, _, _| {
        Box::pin(async move {
            if run.slice.worker.is_some() {
                assert_eq!(run.selection.configuration.agent_id, "antigravity");
                assert!(run.selection.configuration.model.is_none());
            } else {
                assert_eq!(run.selection.configuration.model.as_deref(), Some("large"));
            }
            if run.attempt.slice_id == "api" {
                fs::write(run.cwd.join("tracked"), "result\n").unwrap();
                git(&run.cwd, &["commit", "-qam", "Worker result"]);
            }
            Ok(())
        })
    });
    let service = f.service(port);
    let pump = start(&service);
    f.wait(&api, "completed").await;
    f.wait(&sibling, "completed").await;
    assert!(!f.can_claim());
    let after = f.receipt("api");
    assert_ne!(after, f.base);
    assert!(!f.can_claim());
    f.receipt("tests");
    let join = f.claim().await;
    assert_eq!(join.base_commit, after);
    f.wait(&join.attempt_id, "completed").await;
    f.receipt("join");
    stop(pump).await;
    let cases: Value =
        serde_json::from_str(include_str!("../src/missions/contract/fixtures/cases.json")).unwrap();
    let mut rework = cases["rework"].clone();
    rework[0]["project_id"] = json!(PROJECT);
    rework[0]["worker"] = json!({"agent_id":"antigravity","model":null,"options":{}});
    let db = f.db();
    db.execute(
        "UPDATE lifecycle_state SET round=2,version=version+1,resume_required=1",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO lifecycle_rework VALUES(?,2,?)",
        params![BUILD, rework.to_string()],
    )
    .unwrap();
    let request = id();
    service.resume(MISSION, &request).await.unwrap();
    assert!(
        !f.can_claim(),
        "hook must not clear the shared restart gate"
    );
    f.release_gate();
    let extra = f.claim().await;
    assert_eq!(extra.base_commit, after);
    let pump = start(&service);
    f.wait(&extra.attempt_id, "completed").await;
    stop(pump).await;
    let frozen: String = f
        .db()
        .query_row(
            "SELECT selection_json FROM worker_control WHERE attempt_id=?",
            [&extra.attempt_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&frozen).unwrap()["configuration"],
        rework[0]["worker"]
    );
}

#[tokio::test]
async fn dirty_replacement_and_late_gate_change_never_publish() {
    for reason in ["dirty", "replace", "stale"] {
        let f = Case::new(&["api"]);
        let attempt = f.reserve("api");
        let s = f.service(Arc::new(move |r, _, _| {
            Box::pin(async move {
                match reason {
                    "dirty" => fs::write(r.cwd.join("keep"), "mine").unwrap(),
                    "replace" => {
                        fs::rename(&r.cwd, r.cwd.with_extension("kept")).unwrap();
                        fs::create_dir(&r.cwd).unwrap();
                        fs::write(r.cwd.join("keep"), "mine").unwrap();
                    }
                    _ => {
                        rusqlite::Connection::open(r.data_root.join("host.sqlite3"))
                            .unwrap()
                            .execute("UPDATE lifecycle_state SET version=version+1", [])
                            .unwrap();
                    }
                }
                Ok(())
            })
        }));
        let pump = start(&s);
        f.wait(&attempt, "needs_attention").await;
        stop(pump).await;
        if reason != "stale" {
            assert_eq!(fs::read(f.path(&attempt).join("keep")).unwrap(), b"mine");
        }
        assert_eq!(f.count("lifecycle_completed_attempts"), 0);
    }
}

#[tokio::test]
async fn managed_vibe_requires_proven_mode_and_reuses_selection() {
    for mode in [
        "full_access",
        "ask_for_approval",
        "accept_edits",
        "missing-mode",
        "pi",
        "codex",
        "antigravity",
    ] {
        let f = Case::new(&["api"]);
        let attempt = f.reserve("api");
        if matches!(mode, "pi" | "codex" | "antigravity") {
            f.db()
                .execute(
                    "UPDATE mission_approvals SET selection_json=json_set(
                selection_json,'$.configuration.agent_id',?)",
                    [mode],
                )
                .unwrap();
        }
        let h = harnesses::open(&f.data).unwrap();
        let bin = f.peer(mode);
        let service = f.service(worker_execution::managed_port(h.clone()));
        let http = f.http(&service).await;
        if mode.ends_with("approval") || mode == "accept_edits" {
            http.mode(mode).await;
        }
        let pump = start(&service);
        let supported = mode == "full_access";
        f.wait(&attempt, if supported { "completed" } else { "paused" })
            .await;
        stop(pump).await;
        assert_eq!(bin.join("sent").is_file(), supported);
        if supported {
            assert_eq!(
                fs::read_to_string(bin.join("sent")).unwrap(),
                f.path(&attempt).to_str().unwrap()
            );
        } else {
            assert_eq!(
                http.get().await["workers"][0]["error_code"],
                "policy_unsupported"
            );
        }
        h.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn exact_permission_answer_queues_while_full_and_never_leaks_to_another_attempt() {
    let f = Case::new(&["api", "one", "two"]);
    let api = f.reserve("api");
    let s = f.service(Arc::new(|run, tx, mut stop| {
        Box::pin(async move {
            if run.attempt.slice_id != "api" {
                let _ = stop.wait_for(|s| *s).await;
            } else if let Some(answer) = run.answer {
                assert_eq!(answer.permission_id, PERMISSION);
                assert!(answer.allow);
                assert_eq!(run.checkpoint.as_deref(), Some("before-change"));
            } else {
                tx.send(WorkerEvent::Permission {
                    permission_id: PERMISSION.into(),
                    summary: "Edit README?".into(),
                })
                .await
                .unwrap();
                tx.send(WorkerEvent::Parked("before-change".into()))
                    .await
                    .unwrap();
            }
            Ok(())
        })
    }));
    let http = f.http(&s).await;
    let pump = start(&s);
    f.wait(&api, "waiting_permission").await;
    let one = f.claim().await;
    let two = f.claim().await;
    f.wait(&one.attempt_id, "running").await;
    f.wait(&two.attempt_id, "running").await;
    let route = format!("{api}/permissions/{PERMISSION}");
    let answer = json!({"request_id":id(),"decision":"allow"});
    let (a, b) = tokio::join!(http.post(&route, answer.clone()), http.post(&route, answer));
    assert!(matches!((a, b), (202, 200) | (200, 202)));
    assert_eq!(
        http.post(&route, json!({"request_id":id(),"decision":"deny"}))
            .await,
        409
    );
    assert!(!f.can_claim());
    assert_eq!(http.cmd(&one.attempt_id, "cancel").await, 202);
    f.wait(&one.attempt_id, "cancelled").await;
    f.wait(&api, "completed").await;
    stop(pump).await;
}

#[tokio::test]
async fn pause_narrow_resume_twice_cancel_retry_and_preserve_tree() {
    let assignment = json!({"agent_id":"pi","model":"x","options":{"thought_level":"low"}});
    let f = Case::assigned(
        &["api", "other", "last"],
        &[("api", assignment.clone())],
        false,
    );
    let api = f.reserve("api");
    let (entered, mut calls) = tokio::sync::mpsc::unbounded_channel();
    let s = f.service(Arc::new(move |run, tx, mut stop| {
        entered.send(run.attempt.attempt_id.clone()).unwrap();
        Box::pin(async move {
            if run.checkpoint.is_some() {
                assert_eq!(
                    run.permission_mode,
                    lifecycle_contract::PermissionMode::AcceptEdits
                );
            }
            let _ = stop.wait_for(|s| *s).await;
            tx.send(WorkerEvent::Parked("safe-point".into()))
                .await
                .unwrap();
            Ok(())
        })
    }));
    let http = f.http(&s).await;
    let pump = start(&s);
    f.wait(&api, "running").await;
    http.mode("accept_edits").await;
    f.wait(&api, "paused").await;
    let request = id();
    let (a, b) = tokio::join!(s.resume(MISSION, &request), s.resume(MISSION, &request));
    a.unwrap();
    b.unwrap();
    f.wait(&api, "running").await;
    assert_eq!(http.cmd(&api, "cancel").await, 202);
    f.wait(&api, "cancelled").await;
    fs::write(f.path(&api).join("keep"), "original").unwrap();
    let one = f.claim().await;
    let two = f.claim().await;
    f.wait(&one.attempt_id, "running").await;
    f.wait(&two.attempt_id, "running").await;
    let retry = json!({"request_id":id()});
    let route = format!("{api}/retry");
    assert_eq!(http.post(&route, retry.clone()).await, 202);
    assert!(!f.can_claim());
    assert_eq!(http.cmd(&one.attempt_id, "cancel").await, 202);
    f.wait(&one.attempt_id, "cancelled").await;
    let fresh = f.claim().await;
    assert_ne!(fresh.attempt_id, api);
    assert_eq!(http.post(&route, retry).await, 200);
    assert_eq!(fs::read(f.path(&api).join("keep")).unwrap(), b"original");
    f.wait(&fresh.attempt_id, "running").await;
    wait(|| calls.try_recv().is_ok_and(|key| key == fresh.attempt_id)).await;
    stop(pump).await;
    f.wait(&fresh.attempt_id, "interrupted").await;
    let again = f.service(Arc::new(|run, _, _| {
        Box::pin(async move {
            if run.slice.id == "api" {
                assert_eq!(run.selection.configuration.agent_id, "pi");
                assert_eq!(run.checkpoint.as_deref(), Some("safe-point"));
            }
            Ok(())
        })
    }));
    again.resume(MISSION, &id()).await.unwrap();
    f.release_gate();
    let pump = start(&again);
    f.wait(&fresh.attempt_id, "completed").await;
    stop(pump).await;
    for key in [&api, &fresh.attempt_id] {
        let row: String = f
            .db()
            .query_row(
                "SELECT selection_json FROM worker_control WHERE attempt_id=?",
                [key],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&row).unwrap(),
            json!({"profile_id":null,"configuration":assignment})
        );
    }
}

#[tokio::test]
async fn closed_stop_and_failed_reap_do_not_free_uncertain_capacity() {
    let f = Case::new(&["api", "tests", "other"]);
    let a = f.reserve("api");
    f.reserve("tests");
    let s = f.service(Arc::new(|_, tx, _| {
        Box::pin(async move {
            tx.send(WorkerEvent::ReapFailed).await.unwrap();
            Ok(())
        })
    }));
    let (tx, rx) = watch::channel(false);
    drop(tx);
    s.run_pending(rx).await.unwrap();
    assert_eq!(f.count("worker_runs"), 0);
    let pump = start(&s);
    f.wait(&a, "needs_attention").await;
    assert!(!f.can_claim());
    stop(pump).await;
    assert_eq!(f.count("lifecycle_completed_attempts"), 0);
}

#[tokio::test]
async fn killed_host_does_not_repeat_uncertain_dispatch() {
    const CHILD: &str = "SAKTI_WORKER_TEST_CHILD";
    if let Some(root) = std::env::var_os(CHILD) {
        let service = worker_execution::open(
            root.into(),
            Arc::new(|run, _, _| {
                Box::pin(async move {
                    fs::write(run.data_root.join("sent"), "sent").unwrap();
                    std::future::pending().await
                })
            }),
        )
        .unwrap();
        let (_tx, rx) = watch::channel(false);
        service.run_pending(rx).await.unwrap();
        return;
    }
    let f = Case::new(&["api"]);
    let a = f.reserve("api");
    // The killed process must see an already migrated database.
    drop(f.service(Arc::new(|_, _, _| unreachable!())));
    let mut child = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "killed_host_does_not_repeat_uncertain_dispatch"])
        .env(CHILD, &f.data)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait(|| f.data.join("sent").exists()).await;
    child.kill().await.unwrap();
    f.db()
        .execute(
            "UPDATE lifecycle_state SET resume_required=1,version=version+1",
            [],
        )
        .unwrap();
    let s = f.service(Arc::new(|_, _, _| panic!("uncertain dispatch repeated")));
    f.wait(&a, "interrupted").await;
    let request = id();
    s.resume(MISSION, &request).await.unwrap();
    s.resume(MISSION, &request).await.unwrap();
    f.release_gate();
    let pump = start(&s);
    tokio::time::sleep(Duration::from_millis(250)).await;
    stop(pump).await;
    assert_eq!(f.count("worker_runs"), 1);
    assert_eq!(f.count("lifecycle_completed_attempts"), 0);
}

#[tokio::test]
async fn two_missions_share_exactly_two_slots_and_replay_survives_gate_change() {
    let f = Case::new(&["api", "later"]);
    let first = f.reserve("api");
    let second = f.second_mission();
    let s = f.service(Arc::new(|_, tx, mut cancel| {
        Box::pin(async move {
            let _ = cancel.wait_for(|v| *v).await;
            tx.send(WorkerEvent::Parked("parked".into())).await.unwrap();
            Ok(())
        })
    }));
    let http = f.http(&s).await;
    let pump = start(&s);
    f.wait(&first, "running").await;
    f.wait(&second, "running").await;
    assert_eq!(f.count("worker_runs"), 2);
    assert!(!f.can_claim());
    let request = json!({"request_id":id()});
    let route = format!("{first}/pause");
    assert_eq!(http.post(&route, request.clone()).await, 202);
    f.wait(&first, "paused").await;
    assert!(f.can_claim());
    f.db()
        .execute(
            "UPDATE lifecycle_state SET version=version+1,resume_required=1 WHERE build_id=?",
            [BUILD],
        )
        .unwrap();
    assert!(!f.can_claim());
    assert_eq!(http.post(&route, request.clone()).await, 200);
    assert_eq!(http.post(&format!("{first}/cancel"), request).await, 409);
    assert_eq!(
        http.post(&route, json!({"request_id":id(),"extra":true}))
            .await,
        400
    );
    stop(pump).await;
    f.wait(&second, "interrupted").await;
    f.release_gate();
    let again = f.service(Arc::new(|run, _, _| {
        Box::pin(async move {
            assert_eq!(run.checkpoint.as_deref(), Some("parked"));
            Ok(())
        })
    }));
    let request = id();
    again.resume(MISSION, &request).await.unwrap();
    again.resume(MISSION, &request).await.unwrap();
    let pump = start(&again);
    f.wait(&first, "completed").await;
    stop(pump).await;
    assert_eq!(f.count("worker_runs"), 3);
}

#[tokio::test]
async fn no_permission_slot_release_until_confirmed_park_and_reap() {
    let f = Case::new(&["api", "tests", "later"]);
    let a = f.reserve("api");
    let b = f.reserve("tests");
    let s = f.service(Arc::new(|run, tx, mut stop| {
        Box::pin(async move {
            if run.attempt.slice_id == "api" {
                tx.send(WorkerEvent::Permission {
                    permission_id: PERMISSION.into(),
                    summary: "Edit file?".into(),
                })
                .await
                .unwrap();
            }
            let _ = stop.wait_for(|flag| *flag).await;
            Ok(())
        })
    }));
    let http = f.http(&s).await;
    let pump = start(&s);
    f.wait(&b, "running").await;
    wait(|| f.count("worker_permissions") == 1).await;
    assert!(!f.can_claim());
    let route = format!("{a}/permissions/{PERMISSION}");
    assert_eq!(
        http.post(&route, json!({"request_id":id(),"decision":"allow"}))
            .await,
        409
    );
    stop(pump).await;
    f.wait(&a, "interrupted").await;
    s.resume(MISSION, &id()).await.unwrap();
    assert_eq!(f.count("lifecycle_completed_attempts"), 0);
}

#[tokio::test]
async fn populated_v11_upgrade_is_atomic_and_keeps_old_graph_history() {
    let f = Case::new(&["api"]);
    let a = f.reserve("api");
    let s = f.service(Arc::new(|_, _, _| Box::pin(async { Ok(()) })));
    let pump = start(&s);
    f.wait(&a, "completed").await;
    stop(pump).await;
    let mut db = f.db();
    db.execute_batch(worker_execution::restricted::SCHEMA)
        .unwrap();
    db.pragma_update(None, "user_version", 11).unwrap();
    let snapshot = |db: &rusqlite::Connection| -> (String, String, i64) {
        db.query_row(
            "SELECT graph,selection_json,(SELECT count(*) FROM worker_runs)
             FROM slice_generations CROSS JOIN worker_control",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    };
    let before = snapshot(&db);
    let sql = include_str!("../sql/migrations/012-selection.sql");
    for rollback in [true, false] {
        let tx = db.transaction().unwrap();
        tx.execute_batch(sql).unwrap();
        tx.pragma_update(None, "user_version", 12).unwrap();
        if rollback {
            assert!(tx.execute_batch("CREATE TABLE worker_control(x)").is_err());
            tx.rollback().unwrap();
            assert_eq!(
                db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                11
            );
        } else {
            tx.commit().unwrap();
        }
        assert_eq!(snapshot(&db), before);
    }
    assert!(
        db.execute("UPDATE worker_control SET selection_json='{}'", [])
            .is_err()
    );
    let again = f.service(Arc::new(|_, _, _| panic!("completed attempt replayed")));
    assert_eq!(
        f.http(&again).await.get().await["workers"][0]["selection"]["source"],
        "mission_default"
    );
    assert_eq!(snapshot(&db), before);
}

#[tokio::test]
async fn mismatched_preexisting_control_cannot_launch_even_before_the_migration_guard() {
    let worker = json!({"agent_id":"pi","model":null,"options":{}});
    let f = Case::assigned(&["api"], &[("api", worker)], false);
    let a = f.reserve("api");
    let s = f.service(Arc::new(|_, _, _| panic!("stale selection dispatched")));
    let http = f.http(&s).await;
    assert_eq!(
        http.get().await["workers"][0]["selection"]["agent_id"],
        "pi"
    );
    // The standalone service fixture starts at v10, before the v12 trigger.
    f.db()
        .execute(
            "UPDATE worker_control SET selection_json=(SELECT selection_json FROM mission_approvals)",
            [],
        )
        .unwrap();
    let pump = start(&s);
    f.wait(&a, "needs_attention").await;
    stop(pump).await;
    assert_eq!(http.get().await["workers"][0]["error_code"], "stale_state");
    assert_eq!(f.count("worker_runs"), 0);
}
