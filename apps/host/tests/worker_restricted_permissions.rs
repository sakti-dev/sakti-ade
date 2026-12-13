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

mod worker_restricted_fixtures;

use harnesses::catalog_view;
use mission_diff_fixtures::MISSION;
use serde_json::json;
use std::{fs, os::unix::fs::symlink, sync::Arc, time::Duration};
use tokio::time::timeout;
use worker_execution::restricted;
use worker_execution_fixtures::*;
use worker_restricted_fixtures::{pending, service, setup};

#[tokio::test]
async fn command_decision_is_exact_single_use_and_not_a_completion() {
    // The approved Leader is Vibe; only this slice may use the Pi bridge.
    let pi = json!({"agent_id":"pi","model":null,"options":{}});
    let f = Case::assigned(&["api"], &[("api", pi)], true);
    let attempt = f.reserve("api");
    let (s, mut seen) = service(&f, "two");
    let http = f.http(&s).await;
    http.mode("ask_for_approval").await;
    let pump = start(&s);
    let first = pending(&http).await;
    assert_eq!(
        http.get().await["workers"][0]["selection"]["source"],
        "slice"
    );
    let mut db = f.db();
    assert!(
        db.execute("UPDATE worker_control SET selection_json='{}'", [])
            .is_err()
    );
    for change in [
        "UPDATE worker_runs SET generation=generation+1",
        "UPDATE worker_action_requests SET selection_json='{}'",
        "DELETE FROM lifecycle_current_workers",
    ] {
        let tx = db.transaction().unwrap();
        tx.execute(change, []).unwrap();
        assert_eq!(
            tx.query_row("SELECT count(*) FROM worker_live_actions", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        tx.rollback().unwrap();
    }
    assert!(seen.try_recv().is_err());
    let route = format!("{attempt}/permissions/{first}");
    let answer = json!({"request_id":id(),"decision":"allow"});
    assert_eq!(http.post(&route, json!({"decision":"allow"})).await, 400);
    assert_eq!(
        http.post(&format!("{attempt}/permissions/{}", id()), answer.clone())
            .await,
        404
    );
    let (a, b) = tokio::join!(
        http.post(&route, answer.clone()),
        http.post(&route, answer.clone())
    );
    assert!(matches!((a, b), (200, 202) | (202, 200)));
    assert_eq!(
        timeout(Duration::from_secs(5), seen.recv())
            .await
            .unwrap()
            .unwrap(),
        "allow"
    );
    let second = pending(&http).await;
    assert_ne!(first, second);
    assert_eq!(f.count("worker_action_receipts"), 1);
    assert_eq!(f.count("lifecycle_completed_attempts"), 0);
    assert!(seen.try_recv().is_err());
    assert_eq!(http.post(&route, answer.clone()).await, 200);
    assert_eq!(
        http.post(&route, json!({"request_id":id(),"decision":"allow"}))
            .await,
        409
    );
    assert_eq!(
        http.post(
            &route,
            json!({"request_id":answer["request_id"],"decision":"deny"})
        )
        .await,
        409
    );
    let deny = json!({"request_id":id(),"decision":"deny"});
    let route = format!("{attempt}/permissions/{second}");
    assert_eq!(http.post(&route, deny.clone()).await, 202);
    assert_eq!(http.post(&route, deny).await, 200);
    assert_eq!(
        timeout(Duration::from_secs(5), seen.recv())
            .await
            .unwrap()
            .unwrap(),
        "deny"
    );
    f.wait(&attempt, "completed").await;
    stop(pump).await;
    assert_eq!(f.count("worker_action_receipts"), 2);
    assert_eq!(f.count("worker_action_requests"), 2);
    assert_eq!(
        f.db()
            .query_row(
                "SELECT count(DISTINCT action_sha256) FROM worker_action_requests",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        2
    );
}

#[tokio::test]
async fn only_verified_bounded_builtins_may_skip_the_human_gate() {
    for (case, mode, auto) in [
        ("read", "ask_for_approval", true),
        ("write", "ask_for_approval", false),
        ("edit", "ask_for_approval", false),
        ("write", "accept_edits", true),
        ("edit", "accept_edits", true),
        ("custom", "accept_edits", false),
        ("git", "accept_edits", false),
        ("link", "accept_edits", false),
        ("outside", "accept_edits", false),
        ("command", "accept_edits", false),
    ] {
        let f = setup(&["api"]);
        let attempt = f.reserve("api");
        if case == "link" {
            let tree = f.path(&attempt);
            symlink("../tracked", tree.join("link.ignored")).unwrap();
        }
        let (s, mut seen) = service(&f, case);
        let http = f.http(&s).await;
        http.mode(mode).await;
        let pump = start(&s);
        if !auto {
            let permission = pending(&http).await;
            assert!(seen.try_recv().is_err());
            assert_eq!(
                http.post(
                    &format!("{attempt}/permissions/{permission}"),
                    json!({"request_id":id(),"decision":"deny"})
                )
                .await,
                202
            );
        }
        f.wait(&attempt, "completed").await;
        stop(pump).await;
        assert_eq!(
            seen.try_recv().unwrap(),
            if auto { "allow" } else { "deny" }
        );
        assert_eq!(f.count("worker_action_receipts"), 1);
        assert_eq!(
            fs::read(f.path(&attempt).join("tracked")).unwrap(),
            b"base\n"
        );
    }
}

#[tokio::test]
async fn cancel_and_mode_change_invalidate_the_live_action_and_reap() {
    for cancel in [true, false] {
        let f = setup(&["api"]);
        let attempt = f.reserve("api");
        let (s, mut seen) = service(&f, "command");
        let http = f.http(&s).await;
        http.mode("ask_for_approval").await;
        let pump = start(&s);
        let permission = pending(&http).await;
        if cancel {
            assert_eq!(http.cmd(&attempt, "cancel").await, 202);
        } else {
            http.mode("full_access").await;
        }
        f.wait(&attempt, if cancel { "cancelled" } else { "paused" })
            .await;
        stop(pump).await;
        assert_ne!(seen.try_recv().ok().as_deref(), Some("allow"));
        assert_eq!(f.count("worker_action_receipts"), 0);
        assert_eq!(f.count("worker_runs WHERE reaped=1"), 1);
        assert_eq!(
            http.post(
                &format!("{attempt}/permissions/{permission}"),
                json!({"request_id":id(),"decision":"allow"})
            )
            .await,
            409
        );
        assert_eq!(f.count("lifecycle_completed_attempts"), 0);
    }
}

#[tokio::test]
async fn full_capacity_retains_exact_decision_and_reopening_never_replays_it() {
    let f = setup(&["api", "other", "later"]);
    let attempt = f.reserve("api");
    let other = f.reserve("other");
    let (s, mut seen) = service(&f, "loss");
    let http = f.http(&s).await;
    http.mode("ask_for_approval").await;
    let pump = start(&s);
    let permission = pending(&http).await;
    f.wait(&other, "running").await;
    assert!(!f.can_claim());
    let answer = json!({"request_id":id(),"decision":"allow"});
    assert_eq!(
        http.post(&format!("{other}/permissions/{permission}"), answer.clone())
            .await,
        404
    );
    let route = format!("{attempt}/permissions/{permission}");
    assert_eq!(http.post(&route, answer.clone()).await, 202);
    f.wait(&attempt, "needs_attention").await;
    assert_eq!(seen.try_recv().unwrap(), "allow");
    assert!(f.can_claim());
    stop(pump).await;
    let reopened = f.service(Arc::new(|_, _, _| panic!("stale permission replayed")));
    reopened.resume(MISSION, &id()).await.unwrap();
    let second = f.http(&reopened).await;
    assert_eq!(second.post(&route, answer).await, 200);
    assert_eq!(f.count("worker_action_receipts"), 1);
    assert_eq!(f.count("worker_action_requests WHERE decision='allow'"), 1);
    assert_eq!(f.count("worker_control WHERE intent='resume'"), 0);
    assert_eq!(f.count("lifecycle_completed_attempts"), 0);
    assert!(f.path(&attempt).is_dir());
}

#[tokio::test]
async fn malformed_private_request_does_not_issue_authority() {
    for case in ["bad-frame", "bad-secret", "bad-hash", "bad-context"] {
        let f = setup(&["api"]);
        f.reserve("api");
        let (s, mut seen) = service(&f, case);
        f.http(&s).await.mode("accept_edits").await;
        let pump = start(&s);
        wait(|| f.count("worker_runs WHERE reaped=1") == 1).await;
        stop(pump).await;
        assert!(seen.try_recv().is_err());
        assert_eq!(f.count("worker_action_requests"), 0);
        assert_eq!(f.count("lifecycle_completed_attempts"), 0);
    }
}

#[test]
fn only_the_joined_pi_descriptor_gains_restricted_modes() {
    use worker_runtime_contract::*;
    let full = ModeCapability {
        mode: Mode::FullAccess,
        enforcement: Enforcement::Native,
        restart_on_change: true,
        pending_action_resume: Resume::NoPendingAction,
    };
    let mut base = ProviderCapability {
        agent_id: "pi".into(),
        ready: true,
        modes: vec![full.clone()],
        blocker: None,
    };
    let joined = restricted::capabilities(base.clone());
    assert_eq!(joined.modes.len(), 3);
    assert_eq!(joined.modes[0].mode, Mode::AskForApproval);
    assert_eq!(joined.modes[1].mode, Mode::AcceptEdits);
    assert_eq!(
        joined.modes[0].pending_action_resume,
        Resume::RequiresFreshApproval
    );
    assert_eq!(joined.modes[2], full);
    base.agent_id = "other".into();
    assert_eq!(restricted::capabilities(base.clone()), base);
    base.agent_id = "pi".into();
    base.modes.clear();
    assert_eq!(restricted::capabilities(base.clone()), base);
}

#[tokio::test]
async fn a_failed_claim_cannot_authorize_or_replay_after_restart() {
    for failure in [
        "CREATE TRIGGER deny_receipt BEFORE INSERT ON worker_action_receipts
         BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
        "CREATE TRIGGER change_context AFTER UPDATE OF decision ON worker_action_requests
         BEGIN UPDATE worker_control SET checkpoint='moved' WHERE attempt_id=NEW.attempt_id; END;",
        "CREATE TRIGGER change_action AFTER UPDATE OF decision ON worker_action_requests
         BEGIN UPDATE worker_action_requests SET action_sha256=lower(hex(zeroblob(32)))
               WHERE permission_id=NEW.permission_id; END;",
    ] {
        let f = setup(&["api"]);
        let attempt = f.reserve("api");
        let (s, mut seen) = service(&f, "command");
        f.db().execute_batch(failure).unwrap();
        let http = f.http(&s).await;
        http.mode("ask_for_approval").await;
        let pump = start(&s);
        let permission = pending(&http).await;
        let route = format!("{attempt}/permissions/{permission}");
        let answer = json!({"request_id":id(),"decision":"allow"});
        assert_eq!(http.post(&route, answer.clone()).await, 202);
        f.wait(&attempt, "needs_attention").await;
        stop(pump).await;
        assert_ne!(seen.try_recv().ok().as_deref(), Some("allow"));
        assert_eq!(f.count("worker_action_receipts"), 0);
        assert_eq!(
            f.count("worker_action_requests WHERE decision='allow' AND disposition='abandoned'"),
            1
        );
        let reopened = f.service(Arc::new(|_, _, _| panic!("lost action was replayed")));
        reopened.resume(MISSION, &id()).await.unwrap();
        let http = f.http(&reopened).await;
        assert_eq!(http.post(&route, answer).await, 200);
        assert_eq!(
            http.post(&route, json!({"request_id":id(),"decision":"allow"}))
                .await,
            409
        );
        assert_eq!(f.count("worker_control WHERE intent='resume'"), 0);
        assert_eq!(f.count("lifecycle_completed_attempts"), 0);
    }
}

#[tokio::test]
async fn replacing_the_projection_invalidates_a_pending_http_decision() {
    let f = setup(&["api"]);
    let attempt = f.reserve("api");
    let (s, mut seen) = service(&f, "command");
    let http = f.http(&s).await;
    http.mode("ask_for_approval").await;
    let pump = start(&s);
    let permission = pending(&http).await;
    let tree = f.path(&attempt);
    fs::rename(&tree, tree.with_extension("original")).unwrap();
    fs::create_dir(&tree).unwrap();
    assert_eq!(
        http.post(
            &format!("{attempt}/permissions/{permission}"),
            json!({"request_id":id(),"decision":"allow"})
        )
        .await,
        409
    );
    assert_eq!(http.cmd(&attempt, "cancel").await, 202);
    f.wait(&attempt, "cancelled").await;
    stop(pump).await;
    assert_ne!(seen.try_recv().ok().as_deref(), Some("allow"));
    assert_eq!(f.count("worker_action_receipts"), 0);
    assert_eq!(
        fs::read(tree.with_extension("original").join("tracked")).unwrap(),
        b"base\n"
    );
}

#[tokio::test]
async fn no_full_access_interposition_or_legacy_permission_upgrade() {
    let f = setup(&["api"]);
    let attempt = f.reserve("api");
    let s = f.service(restricted::wrap(
        Arc::new(|run, events, _| {
            Box::pin(async move {
                assert_eq!(
                    run.permission_mode,
                    lifecycle_contract::PermissionMode::FullAccess
                );
                events
                    .send(worker_execution::WorkerEvent::Permission {
                        permission_id: PERMISSION.into(),
                        summary: "old question".into(),
                    })
                    .await
                    .unwrap();
                events
                    .send(worker_execution::WorkerEvent::Parked("old".into()))
                    .await
                    .unwrap();
                Ok(())
            })
        }),
        Arc::new(|_, _, _, _| panic!("Full Access entered the restricted bridge")),
    ));
    let pump = start(&s);
    f.wait(&attempt, "waiting_permission").await;
    stop(pump).await;
    let original = f.path(&attempt);
    f.db().execute_batch(restricted::SCHEMA).unwrap();
    let reopened = f.service(Arc::new(|_, _, _| panic!("legacy authority was reused")));
    reopened.resume(MISSION, &id()).await.unwrap();
    let http = f.http(&reopened).await;
    assert_eq!(
        http.post(
            &format!("{attempt}/permissions/{PERMISSION}"),
            json!({"request_id":id(),"decision":"allow"})
        )
        .await,
        409
    );
    assert_eq!(
        http.get().await["workers"][0]["error_code"],
        "fresh_approval_required"
    );
    assert_eq!(f.count("worker_permissions WHERE applied_by IS NULL"), 1);
    assert_eq!(f.count("worker_action_receipts"), 0);
    assert!(original.join("tracked").is_file());
}

#[tokio::test]
async fn v11_default_action_keeps_its_exact_decision_and_cannot_replay_after_upgrade() {
    let f = setup(&["api"]);
    let attempt = f.reserve("api");
    let (s, mut seen) = worker_restricted_fixtures::v11(&f, "command");
    let http = f.http(&s).await;
    http.mode("ask_for_approval").await;
    let pump = start(&s);
    let permission = pending(&http).await;
    let route = format!("{attempt}/permissions/{permission}");
    let answer = json!({"request_id":id(),"decision":"deny"});
    assert_eq!(http.post(&route, answer.clone()).await, 202);
    f.wait(&attempt, "completed").await;
    stop(pump).await;
    assert_eq!(seen.try_recv().unwrap(), "deny");
    let mut db = f.db();
    let tx = db.transaction().unwrap();
    tx.execute_batch(include_str!(
        "../src/worker_execution/worker_selection_v12.sql"
    ))
    .unwrap();
    tx.commit().unwrap();
    let reopened = f.service(Arc::new(|_, _, _| panic!("prior decision replayed")));
    let after = f.http(&reopened).await;
    assert_eq!(after.post(&route, answer).await, 200);
    assert_eq!(
        after
            .post(&route, json!({"request_id":id(),"decision":"allow"}))
            .await,
        409
    );
    assert_eq!(f.count("worker_action_receipts WHERE decision='deny'"), 1);
    assert_eq!(f.count("worker_runs"), 1);
    assert_eq!(f.count("worker_live_actions"), 0);
}
