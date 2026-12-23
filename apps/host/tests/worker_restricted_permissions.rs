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
#[path = "../src/workers/execution/mod.rs"]
mod worker_execution;
mod worker_execution_fixtures;
#[allow(dead_code, reason = "Shared by Worker adapter tests")]
#[path = "../src/workers/contract/mod.rs"]
mod worker_runtime_contract;

mod worker_restricted_fixtures;

#[allow(dead_code, reason = "Standalone tests mount selected Host modules")]
#[path = "../src/db/shared.rs"]
mod db;
use harnesses::catalog;
use mission_diff_fixtures::MISSION;
use reylo::sqlx;
use serde_json::json;
use std::{fs, sync::Arc, time::Duration};
use tokio::time::timeout;
use worker_execution::restricted;
use worker_execution_fixtures::*;
use worker_restricted_fixtures::{pending, service, setup};

#[tokio::test]
async fn command_decision_is_exact_single_use_and_not_a_completion() {
    // The approved Leader is Vibe; only this slice may use the Pi bridge.
    let pi = json!({"agent_id":"pi","model":null,"options":{}});
    let f = Case::assigned(&["api"], &[("api", pi)], true).await;
    let attempt = f.reserve("api").await;
    let (s, mut seen) = service(&f, "two").await;
    let http = f.http(&s).await;
    http.mode("ask_for_approval").await;
    let pump = start(&s);
    let first = pending(&http).await;
    assert_eq!(
        http.get().await["workers"][0]["selection"]["source"],
        "slice"
    );
    let db = f.db().await;
    assert!(
        sqlx::query("UPDATE worker_control SET selection_json='{}'")
            .execute(&db)
            .await
            .is_err()
    );
    for change in [
        "UPDATE worker_runs SET generation=generation+1",
        "UPDATE worker_action_requests SET selection_json='{}'",
        "DELETE FROM lifecycle_current_workers",
    ] {
        let mut tx = db.begin().await.unwrap();
        sqlx::query(change).execute(&mut *tx).await.unwrap();
        let live: i64 = sqlx::query_scalar("SELECT count(*) FROM worker_live_actions")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(live, 0);
        tx.rollback().await.unwrap();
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
    assert_eq!(f.count("worker_action_receipts").await, 1);
    assert_eq!(f.count("lifecycle_completed_attempts").await, 0);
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
    assert_eq!(f.count("worker_action_receipts").await, 2);
    assert_eq!(f.count("worker_action_requests").await, 2);
    let distinct: i64 =
        sqlx::query_scalar("SELECT count(DISTINCT action_sha256) FROM worker_action_requests")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(distinct, 2);
}

#[tokio::test]
async fn cancel_and_mode_change_invalidate_the_live_action_and_reap() {
    for cancel in [true, false] {
        let f = setup(&["api"]).await;
        let attempt = f.reserve("api").await;
        let (s, mut seen) = service(&f, "command").await;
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
        assert_eq!(f.count("worker_action_receipts").await, 0);
        assert_eq!(f.count("worker_runs WHERE reaped=1").await, 1);
        assert_eq!(
            http.post(
                &format!("{attempt}/permissions/{permission}"),
                json!({"request_id":id(),"decision":"allow"})
            )
            .await,
            409
        );
        assert_eq!(f.count("lifecycle_completed_attempts").await, 0);
    }
}

#[tokio::test]
async fn full_capacity_retains_exact_decision_and_reopening_never_replays_it() {
    let f = setup(&["api", "other", "later"]).await;
    let attempt = f.reserve("api").await;
    let other = f.reserve("other").await;
    let (s, mut seen) = service(&f, "loss").await;
    let http = f.http(&s).await;
    http.mode("ask_for_approval").await;
    let pump = start(&s);
    let permission = pending(&http).await;
    f.wait(&other, "running").await;
    assert!(!f.can_claim().await);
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
    assert!(f.can_claim().await);
    stop(pump).await;
    let reopened = f
        .service(Arc::new(|_, _, _| panic!("stale permission replayed")))
        .await;
    reopened.resume(MISSION, &id()).await.unwrap();
    let second = f.http(&reopened).await;
    assert_eq!(second.post(&route, answer).await, 200);
    assert_eq!(f.count("worker_action_receipts").await, 1);
    assert_eq!(
        f.count("worker_action_requests WHERE decision='allow'")
            .await,
        1
    );
    assert_eq!(f.count("worker_control WHERE intent='resume'").await, 0);
    assert_eq!(f.count("lifecycle_completed_attempts").await, 0);
    assert!(f.path(&attempt).is_dir());
}

#[tokio::test]
async fn malformed_private_request_does_not_issue_authority() {
    for case in ["bad-id", "bad-hash", "bad-context"] {
        let f = setup(&["api"]).await;
        f.reserve("api").await;
        let (s, mut seen) = service(&f, case).await;
        f.http(&s).await.mode("accept_edits").await;
        let pump = start(&s);
        wait_async(|| async { f.count("worker_runs WHERE reaped=1").await == 1 }).await;
        stop(pump).await;
        assert!(seen.try_recv().is_err());
        assert_eq!(f.count("worker_action_requests").await, 0);
        assert_eq!(f.count("lifecycle_completed_attempts").await, 0);
    }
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
        let f = setup(&["api"]).await;
        let attempt = f.reserve("api").await;
        let (s, mut seen) = service(&f, "command").await;
        let db = f.db().await;
        sqlx::raw_sql(failure).execute(&db).await.unwrap();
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
        assert_eq!(f.count("worker_action_receipts").await, 0);
        assert_eq!(
            f.count("worker_action_requests WHERE decision='allow' AND disposition='abandoned'")
                .await,
            1
        );
        let reopened = f
            .service(Arc::new(|_, _, _| panic!("lost action was replayed")))
            .await;
        reopened.resume(MISSION, &id()).await.unwrap();
        let http = f.http(&reopened).await;
        assert_eq!(http.post(&route, answer).await, 200);
        assert_eq!(
            http.post(&route, json!({"request_id":id(),"decision":"allow"}))
                .await,
            409
        );
        assert_eq!(f.count("worker_control WHERE intent='resume'").await, 0);
        assert_eq!(f.count("lifecycle_completed_attempts").await, 0);
    }
}

#[tokio::test]
async fn replacing_the_projection_invalidates_a_pending_http_decision() {
    let f = setup(&["api"]).await;
    let attempt = f.reserve("api").await;
    let (s, mut seen) = service(&f, "command").await;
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
    assert_eq!(f.count("worker_action_receipts").await, 0);
    assert_eq!(
        fs::read(tree.with_extension("original").join("tracked")).unwrap(),
        b"base\n"
    );
}

#[tokio::test]
async fn no_full_access_interposition_or_legacy_permission_upgrade() {
    let f = setup(&["api"]).await;
    let attempt = f.reserve("api").await;
    let s = f
        .service(Arc::new(|run, events, _| {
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
        }))
        .await;
    let pump = start(&s);
    f.wait(&attempt, "waiting_permission").await;
    stop(pump).await;
    let original = f.path(&attempt);
    let db = f.db().await;
    sqlx::raw_sql(restricted::SCHEMA)
        .execute(&db)
        .await
        .unwrap();
    let reopened = f
        .service(Arc::new(|_, _, _| panic!("legacy authority was reused")))
        .await;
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
    assert_eq!(
        f.count("worker_permissions WHERE applied_by IS NULL").await,
        1
    );
    assert_eq!(f.count("worker_action_receipts").await, 0);
    assert!(original.join("tracked").is_file());
}

#[tokio::test]
async fn v11_default_action_keeps_its_exact_decision_and_cannot_replay_after_upgrade() {
    let f = setup(&["api"]).await;
    let attempt = f.reserve("api").await;
    let (s, mut seen) = worker_restricted_fixtures::v11(&f, "command").await;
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
    let db = f.db().await;
    let mut tx = db.begin().await.unwrap();
    sqlx::raw_sql(include_str!("fixtures/schema/selection.sql"))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let reopened = f
        .service(Arc::new(|_, _, _| panic!("prior decision replayed")))
        .await;
    let after = f.http(&reopened).await;
    assert_eq!(after.post(&route, answer).await, 200);
    assert_eq!(
        after
            .post(&route, json!({"request_id":id(),"decision":"allow"}))
            .await,
        409
    );
    assert_eq!(
        f.count("worker_action_receipts WHERE decision='deny'")
            .await,
        1
    );
    assert_eq!(f.count("worker_runs").await, 1);
    assert_eq!(f.count("worker_live_actions").await, 0);
}
