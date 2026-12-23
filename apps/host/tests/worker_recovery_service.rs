//! Recovery-only Axum, real v12 + frozen notice schema and a gated no-tools Leader.
#![allow(dead_code, unused_imports)]
#[path = "../src/agents/mod.rs"]
mod agents;
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[path = "../src/harnesses/mod.rs"]
mod harnesses;
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
#[path = "../src/missions/diffs/mod.rs"]
mod mission_diffs;
#[path = "../src/missions/lifecycle/mod.rs"]
mod mission_lifecycle;
#[path = "../src/missions/verify/mod.rs"]
mod mission_verify;
#[path = "../src/plan/mod.rs"]
mod plan;
#[path = "../src/projects/mod.rs"]
mod projects;
mod support;
#[path = "../src/missions/work_slices/mod.rs"]
mod work_slices;
#[path = "../src/workers/attempt_details/mod.rs"]
mod worker_attempt_details;
mod worker_attempt_details_fixtures;
#[path = "../src/workers/execution/mod.rs"]
mod worker_execution;
#[path = "../src/missions/integration/mod.rs"]
mod worker_integration;
#[path = "../src/workers/contract/mod.rs"]
mod worker_runtime_contract;

#[path = "../src/workers/recovery/mod.rs"]
mod worker_recovery;
mod worker_recovery_fixtures;

#[allow(dead_code, reason = "Standalone tests mount selected Host modules")]
#[path = "../src/db/shared.rs"]
mod db;
use harnesses::catalog;
use reylo::sqlx::{
    self, ConnectOptions as _, Connection as _, SqliteConnection, sqlite::SqliteConnectOptions,
};
use sakti_runtime_contract::{DispatchState, RunPurpose};
use serde_json::{Value, json};
use std::{os::unix::fs::PermissionsExt, sync::Arc, time::Duration};
use worker_attempt_details_fixtures::{A, F, M, N, OTHER, R, SECRET, SELECTED, id, legacy};
use worker_recovery::inspect_sqlx;
use worker_recovery_fixtures::*;

#[tokio::test]
async fn frozen_scope_get_has_no_side_effects_and_no_foreign_or_raw_data() {
    let f = fixture().await;
    let path = path();
    for index in [0, 3] {
        let case = &cases()[index];
        let mut route = case["path"].as_str().unwrap().to_owned();
        if index == 3 {
            // A is the API attempt in this fixture. Ask for it under Desktop.
            route = route.replace("/api/", "/desktop/");
        }
        let result = f
            .request("GET", &route, case["status"].as_u64().unwrap() as u16)
            .await;
        assert_eq!(result, case["response_body"]);
    }
    assert_eq!(f.get(&path.replace(A, F)).await["state"], "none");
    f.error(&path.replace(M, N), 404, "attempt_not_found").await;
    f.error(&path.replace(M, &id()), 404, "mission_not_found")
        .await;
    f.error(&path.replace("api", "other"), 404, "work_slice_not_found")
        .await;
    f.error(&path.replace(A, &id()), 404, "attempt_not_found")
        .await;
    for bad in [
        path.replace("api", "bad.slice"),
        path.replace(A, "bad"),
        path.replace(M, "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA"),
        format!("{path}?file=/etc"),
    ] {
        f.error(&bad, 400, "invalid_request").await;
    }
    for method in ["POST", "PUT", "DELETE", "OPTIONS"] {
        assert_eq!(
            f.request(method, &path, 405).await["code"],
            "method_not_allowed"
        );
    }
    f.request("HEAD", &path, 405).await;
    assert_eq!(count(&f.db).await, 0);
    sqlx::raw_sql("DROP TABLE worker_recovery_notices")
        .execute(&f.db)
        .await
        .unwrap();
    f.error(&path, 503, "store_unavailable").await;
}

#[tokio::test]
async fn exact_attempt_keys_utf8_suffix_and_sensitive_evidence_omission() {
    let f = fixture().await;
    let (mut b, mut a) = keys();
    let mut conn = f.db.acquire().await.unwrap();
    let tail = format!("{}!", "界".repeat(3000));
    sqlx::query("UPDATE worker_runs SET output=? WHERE attempt_id=?")
        .bind(&tail)
        .bind(A)
        .execute(&mut *conn)
        .await
        .unwrap();
    let evidence = inspect_sqlx(&mut conn, &b, &a).await.unwrap().unwrap();
    assert_eq!(evidence.title, "API check");
    assert_eq!(evidence.dependencies, ["desktop"]);
    assert_eq!(evidence.error_code, "protocol_error");
    assert_eq!(
        evidence.last_reply.unwrap(),
        format!("{}!", "界".repeat(2730))
    );
    for unsafe_text in [
        "Permission request: confidential approval",
        "Bearer private-value",
        "/home/me/private",
        "sk-1234567890abcdefghijklmnop",
        r#"{"jsonrpc":"2.0","id":2}"#,
        "session_token=sensitive",
        "first\u{0}second",
        ".env.local",
        "PRIVATE_FIXTURE_ONLY",
    ] {
        sqlx::query("UPDATE worker_runs SET output=? WHERE attempt_id=?")
            .bind(unsafe_text)
            .bind(A)
            .execute(&mut *conn)
            .await
            .unwrap();
        assert!(
            inspect_sqlx(&mut conn, &b, &a)
                .await
                .unwrap()
                .unwrap()
                .last_reply
                .is_none()
        );
    }
    a.project_id = OTHER.into();
    assert!(inspect_sqlx(&mut conn, &b, &a).await.unwrap().is_none());
    a = keys().1;
    a.attempt_id = F.into();
    assert!(inspect_sqlx(&mut conn, &b, &a).await.unwrap().is_none());
    a = keys().1;
    b.spec_revision += 1;
    assert!(inspect_sqlx(&mut conn, &b, &a).await.unwrap().is_none());
    b = keys().0;
    b.mission_id = N.into();
    assert!(inspect_sqlx(&mut conn, &b, &a).await.unwrap().is_none());
}

#[tokio::test]
async fn ineligible_errors_and_unproven_authority_never_enqueue() {
    let f = fixture().await;
    let db = &f.db;
    let mut conn = db.acquire().await.unwrap();
    let (b, a) = keys();
    for code in [
        "auth_required",
        "runtime_unavailable",
        "runtime_cancelled",
        "policy_unsupported",
        "dispatch_uncertain",
        "user_cancelled",
        "fresh_approval_required",
        "permission_action_uncertain",
        "reap_unconfirmed",
        "host_interrupted",
        "worktree_changed",
        "unsupported_configuration",
        "invalid_permission",
        "stale_state",
    ] {
        sqlx::query("UPDATE lifecycle_worker_attempts SET error_code=?")
            .bind(code)
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query("UPDATE worker_runs SET error_code=?")
            .bind(code)
            .execute(&mut *conn)
            .await
            .unwrap();
        discover(&mut conn).await.unwrap();
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM worker_recovery_notices")
            .fetch_one(&mut *conn)
            .await
            .unwrap();
        assert_eq!(n, 0, "{code}");
    }
    for code in ["reply_too_large", "dirty_worktree", "protocol_error"] {
        sqlx::query("UPDATE lifecycle_worker_attempts SET error_code=?")
            .bind(code)
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query("UPDATE worker_runs SET error_code=?")
            .bind(code)
            .execute(&mut *conn)
            .await
            .unwrap();
        assert_eq!(
            inspect_sqlx(&mut conn, &b, &a)
                .await
                .unwrap()
                .unwrap()
                .error_code,
            code
        );
    }
    for edit in [
        "DELETE FROM lifecycle_integrations",
        "UPDATE lifecycle_state SET resume_required=1",
        "UPDATE lifecycle_state SET phase='verify'",
        "UPDATE mission_delivery_gate SET approved_revision=NULL",
        "UPDATE build_authorizations SET state='preparing'",
        "UPDATE projects SET root_path='/changed'",
        "DELETE FROM specify_approvals",
        r#"UPDATE specify_revisions SET content='{"markdown":"other","projects":[]}'"#,
        "UPDATE worker_control SET intent='retry'",
        "UPDATE worker_control SET checkpoint='stopped'",
        "UPDATE worker_runs SET dispatch='unknown'",
        "UPDATE worker_runs SET reaped=0",
        "UPDATE worker_runs SET error_code='runtime_cancelled'",
        "UPDATE worker_runs SET generation=4",
        "UPDATE worker_runs SET process_group=NULL",
        "UPDATE lifecycle_worker_attempts SET state='interrupted'",
        "UPDATE lifecycle_worker_attempts SET state='cancelled'",
        "UPDATE lifecycle_worker_attempts SET directory_id='moved'",
        "DELETE FROM lifecycle_current_workers",
        "INSERT INTO lifecycle_completed_attempts SELECT attempt_id,base_commit FROM slice_attempts WHERE slice_id='api'",
        "INSERT INTO worker_action_requests SELECT operation_id,attempt_id,operation_id,
           printf('%064d',0),printf('%064d',0),'private','ask_for_approval','{}','/p','d',
           NULL,'a','b',1,1,0,NULL,'open' FROM worker_runs",
    ] {
        let mut tx = conn.begin().await.unwrap();
        sqlx::raw_sql(edit).execute(&mut *tx).await.unwrap();
        assert!(
            inspect_sqlx(&mut tx, &b, &a).await.unwrap().is_none(),
            "{edit}"
        );
        tx.rollback().await.unwrap();
    }
    let op: String = sqlx::query_scalar("SELECT operation_id FROM worker_runs WHERE attempt_id=?")
        .bind(A)
        .fetch_one(&mut *conn)
        .await
        .unwrap();
    drop(conn);
    legacy(db, A, &op, None).await;
    sqlx::raw_sql("UPDATE worker_control SET checkpoint=NULL,permission_id=NULL")
        .execute(db)
        .await
        .unwrap();
    let mut conn = db.acquire().await.unwrap();
    discover(&mut conn).await.unwrap();
    drop(conn);
    assert_eq!(count(db).await, 0);
}

async fn discover(db: &mut SqliteConnection) -> sqlx::Result<()> {
    let mut cursor = String::new();
    while let Some(next) = worker_recovery::scan_sqlx(db, &cursor).await? {
        cursor = next;
    }
    Ok(())
}

#[tokio::test]
async fn competing_discovery_scans_freeze_one_notice() {
    let f = fixture().await;
    let barrier = Arc::new(tokio::sync::Barrier::new(4));
    let scans: Vec<_> = (0..4)
        .map(|_| {
            let barrier = barrier.clone();
            let file = f.root.join("host.sqlite3");
            tokio::spawn(async move {
                let mut db = SqliteConnectOptions::new()
                    .filename(file)
                    .busy_timeout(Duration::from_secs(5))
                    .connect()
                    .await
                    .unwrap();
                barrier.wait().await;
                discover(&mut db).await.unwrap();
            })
        })
        .collect();
    for scan in scans {
        scan.await.unwrap();
    }
    assert_eq!(count(&f.db).await, 1);
    let ok: bool = sqlx::query_scalar(
        "SELECT attempt_id=? AND worker_version=3 AND phase_version=1
          AND error_code='protocol_error' AND state='queued' FROM worker_recovery_notices",
    )
    .bind(A)
    .fetch_one(&f.db)
    .await
    .unwrap();
    assert!(ok);
}

#[tokio::test]
async fn real_dispatch_commits_once_and_never_controls_the_worker() {
    let f = fixture().await;
    let mut pump = Pump::start(&f);
    let (request, reply) = pump.call().await;
    assert_eq!(request.purpose, RunPurpose::Specify);
    let approved: sakti_protocol::AgentSelection = serde_json::from_str(SELECTED).unwrap();
    assert_eq!(request.selection, approved);
    assert!(request.history.is_empty());
    assert!(request.cwd.starts_with(f.root.join("leader-cwd")));
    assert_eq!(request.cwd.read_dir().unwrap().count(), 0);
    assert_eq!(
        request.cwd.metadata().unwrap().permissions().mode() & 0o077,
        0
    );
    assert!(!request.prompt.contains(SECRET));
    let packet: Value = serde_json::from_str(&request.prompt).unwrap();
    assert_eq!(
        packet,
        json!({"title":"API check","error_code":"protocol_error",
        "dependencies":["desktop"],"last_reply":"check failed"})
    );
    assert_eq!(f.get(&path()).await["state"], "dispatching");
    let expected = cases()[1]["response_body"].clone();
    reply.send(Ok(expected["advice"].to_string())).unwrap();
    wait_state(&f.db, "ready").await;
    assert_eq!(f.get(&path()).await, expected);
    assert!(!request.cwd.exists());
    pump.end().await;
    assert_eq!(count(&f.db).await, 1);
    let ok: bool = sqlx::query_scalar(
        "SELECT state='failed' AND version=3 AND intent IS NULL AND NOT EXISTS
         (SELECT 1 FROM worker_commands) AND NOT EXISTS (SELECT 1 FROM lifecycle_leader_events)
         FROM lifecycle_worker_attempts JOIN worker_control USING(attempt_id) WHERE attempt_id=?",
    )
    .bind(A)
    .fetch_one(&f.db)
    .await
    .unwrap();
    assert!(ok);
    retry(&f.db).await;
    assert_eq!(f.get(&path()).await, cases()[2]["response_body"]);
    assert_eq!(f.get(&path().replace(A, R)).await["state"], "none");
    assert_eq!(state(&f.db).await, "ready"); // GET suppressed the stale result without writing.
}

#[tokio::test]
async fn retry_phase_restart_version_and_result_races_suppress_late_publication() {
    for change in [
        "retry",
        "UPDATE lifecycle_state SET phase='verify',version=version+1",
        "UPDATE lifecycle_state SET resume_required=1",
        "UPDATE lifecycle_state SET version=version+1",
        "UPDATE lifecycle_worker_attempts SET version=version+1",
        "UPDATE worker_runs SET output='different'",
        "UPDATE worker_runs SET output='changed prefix' || printf('%08192d',0)",
        "UPDATE worker_runs SET process_group=888",
        "UPDATE worker_runs SET dispatch='unknown'",
        "UPDATE mission_delivery_gate SET approved_revision=NULL",
    ] {
        let f = fixture().await;
        if change.contains("changed prefix") {
            sqlx::raw_sql("UPDATE worker_runs SET output='previous prefix' || printf('%08192d',0)")
                .execute(&f.db)
                .await
                .unwrap();
        }
        let mut pump = Pump::start(&f);
        let (_, barrier) = pump.call().await;
        if change == "retry" {
            retry(&f.db).await;
        } else {
            sqlx::raw_sql(change).execute(&f.db).await.unwrap();
        }
        barrier.send(Ok(ASK.into())).unwrap();
        wait_state(&f.db, "stale").await;
        assert_eq!(f.get(&path()).await, cases()[2]["response_body"]);
        pump.end().await;
    }
}

#[tokio::test]
async fn queued_restart_waits_for_resume_and_rechecks_frozen_versions() {
    for stale in [false, true] {
        let f = fixture().await;
        let mut conn = f.db.acquire().await.unwrap();
        discover(&mut conn).await.unwrap();
        sqlx::raw_sql("UPDATE lifecycle_state SET resume_required=1")
            .execute(&mut *conn)
            .await
            .unwrap();
        assert!(
            worker_recovery::claim_sqlx(&mut conn)
                .await
                .unwrap()
                .is_none()
        );
        drop(conn);
        assert_eq!(state(&f.db).await, "queued");
        if stale {
            sqlx::raw_sql("UPDATE lifecycle_state SET version=version+1")
                .execute(&f.db)
                .await
                .unwrap();
        }
        let mut pump = Pump::start(&f);
        sqlx::raw_sql("UPDATE lifecycle_state SET resume_required=0")
            .execute(&f.db)
            .await
            .unwrap();
        if stale {
            wait_state(&f.db, "stale").await;
        } else {
            pump.call().await.1.send(Ok(ASK.into())).unwrap();
            wait_state(&f.db, "ready").await;
            assert_eq!(f.get(&path()).await["advice"]["action"], "ask_user");
        }
        pump.end().await;
    }
}

#[tokio::test]
async fn in_flight_death_and_shutdown_are_durable_and_never_replayed() {
    for crash in [true, false] {
        let f = fixture().await;
        let mut pump = Pump::start(&f);
        let (_, _barrier) = pump.call().await;
        assert_eq!(state(&f.db).await, "dispatching");
        if crash {
            pump.task.abort();
            assert!(pump.task.await.unwrap_err().is_cancelled());
        } else {
            pump.end().await;
        }
        let restarted = Pump::start(&f);
        wait_state(&f.db, "unavailable").await;
        restarted.end().await;
        assert_eq!(count(&f.db).await, 1);
        assert_eq!(f.get(&path()).await["advice"], Value::Null);
    }
}

#[tokio::test]
async fn advice_publication_retries_a_busy_store_without_replaying_the_turn() {
    let f = fixture().await;
    let mut pump = Pump::start(&f);
    let (_, response) = pump.call().await;
    let tx = f.db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    response.send(Ok(ASK.into())).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(2300)).await;
    tx.commit().await.unwrap();
    wait_state(&f.db, "ready").await;
    assert_eq!(count(&f.db).await, 1);
    pump.end().await;
}

#[tokio::test]
async fn malformed_oversize_or_uncertain_replies_are_terminal_unavailable() {
    for bad in [
        Err(DispatchState::NotDispatched),
        Err(DispatchState::Dispatched),
        Ok("not JSON".into()),
        Ok(" ".repeat(32768) + ASK),
        Ok(r#"["retry","why",null]"#.into()),
        Ok(r#"{"action":"retry","reason":"why"}"#.into()),
        Ok(ASK.replace("ask_user", "approve")),
        Ok(ASK.replace(r#""ask_user""#, r#"{"retry":null}"#)),
        Ok(ASK.replace("null", r#""private_fixture_only""#)),
        Ok(ASK.replacen('{', r#"{"command":"go","#, 1)),
        Ok(ASK.replace("Review the failed check.", " ")),
        Ok(ASK.replace("Review the failed check.", &"é".repeat(513))),
        Ok(ASK.replace("null", &format!(r#""{}""#, "é".repeat(2049)))),
        Ok(ASK.replace("null", r#"" ""#)),
        Ok(ASK.replace("null", r#""/home/me/private""#)),
        Ok(ASK.replace("null", r#""authorization: Bearer private""#)),
        Ok(ASK.replace("null", r#""git reset --hard""#)),
        Ok(ASK.replace("null", r#""https://example.invalid""#)),
    ] {
        let f = fixture().await;
        let mut pump = Pump::start(&f);
        pump.call().await.1.send(bad).unwrap();
        wait_state(&f.db, "unavailable").await;
        let value = f.get(&path()).await;
        assert_eq!(value["state"], "unavailable");
        assert_eq!(value["advice"], Value::Null);
        pump.end().await;
    }
}

#[tokio::test]
async fn revalidate_on_claim_and_again_on_read_without_reflecting_stored_data() {
    let f = fixture().await;
    let mut conn = f.db.acquire().await.unwrap();
    discover(&mut conn).await.unwrap();
    drop(conn);
    retry(&f.db).await;
    let mut conn = f.db.acquire().await.unwrap();
    assert!(
        worker_recovery::claim_sqlx(&mut conn)
            .await
            .unwrap()
            .is_none()
    );
    drop(conn);
    assert_eq!(state(&f.db).await, "stale");

    let f = fixture().await;
    let mut conn = f.db.acquire().await.unwrap();
    discover(&mut conn).await.unwrap();
    drop(conn);
    let unsafe_advice = ASK.replace("null", r#""/private/PRIVATE_FIXTURE_ONLY""#);
    sqlx::query("UPDATE worker_recovery_notices SET state='ready',advice_json=?")
        .bind(unsafe_advice)
        .execute(&f.db)
        .await
        .unwrap();
    f.error(&path(), 503, "store_unavailable").await;
    assert_eq!(state(&f.db).await, "ready");
}

#[tokio::test]
async fn proven_non_dispatch_never_reads_an_earlier_generations_text() {
    let f = fixture().await;
    sqlx::raw_sql(
        "UPDATE worker_runs SET dispatch='not_dispatched',process_group=NULL,output='';
         UPDATE lifecycle_worker_attempts SET state='needs_attention',error_code='dirty_worktree' WHERE slice_id='api';
         UPDATE worker_runs SET error_code='dirty_worktree';
         UPDATE worker_control SET safe=1;",
    )
    .execute(&f.db)
    .await
    .unwrap();
    worker_attempt_details_fixtures::run(&f.db, A, 1, None).await;
    let (b, a) = keys();
    let mut conn = f.db.acquire().await.unwrap();
    let packet = inspect_sqlx(&mut conn, &b, &a).await.unwrap().unwrap();
    assert!(packet.last_reply.is_none());
    assert_eq!(packet.error_code, "dirty_worktree");
    sqlx::raw_sql("UPDATE worker_control SET safe=0")
        .execute(&mut *conn)
        .await
        .unwrap();
    discover(&mut conn).await.unwrap();
    drop(conn);
    assert_eq!(count(&f.db).await, 0);
}
