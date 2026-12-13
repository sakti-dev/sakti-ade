//! Standalone Axum + the real accepted graph and v11 schemas. No active Worker required.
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
#[path = "../src/worker_execution/mod.rs"]
mod worker_execution;
#[path = "../src/missions/integration/mod.rs"]
mod worker_integration;
#[path = "../src/worker_runtime_contract.rs"]
mod worker_runtime_contract;

use builds::db;
use harnesses::catalog_view;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use worker_attempt_details_fixtures::*;

#[tokio::test]
async fn frozen_cases_and_retry_keep_pre_prompt_failure_on_its_own_id() {
    let f = Fixture::new();
    f.check(0).await;
    f.error(&history(), 404, "work_slice_not_found").await;
    graph(&f.db, M, B);
    failed(&f.db);
    f.check(1).await;
    let first = f.get(&detail(A)).await;
    assert!(first["latest_run"].is_null());
    assert_eq!(first["attempt"]["error_code"], "auth_required");
    run(&f.db, A, 1, Some("auth_required"));
    f.check(2).await;
    f.db.execute("DELETE FROM slice_attempts WHERE attempt_id=?", [A])
        .unwrap();
    reserve(&f.db, "desktop", R, None);
    worker(&f.db, B, "desktop", R, "running", None);
    bind(&f.db, "desktop", R);
    f.check(3).await;
    f.check(6).await;
    assert_eq!(f.get(&blockers()).await["blockers"], json!([]));
    assert!(f.get(&detail(R)).await["latest_run"].is_null());
    assert_eq!(
        f.get(&detail(A)).await["latest_run"]["error_code"],
        "auth_required"
    );
}

#[tokio::test]
async fn reservation_without_worker_empty_slice_and_no_reconciliation_on_get() {
    let f = Fixture::new();
    graph(&f.db, M, B);
    reserve(&f.db, "desktop", F, Some("preparation_failed"));
    let file = f.root.join("host.sqlite3");
    let before = std::fs::read(&file).unwrap();
    let version = || {
        f.db.pragma_query_value(None, "data_version", |r| r.get::<_, u64>(0))
            .unwrap()
    };
    let old = version();
    for _ in 0..2 {
        f.check(4).await;
        assert_eq!(
            f.get(&blockers()).await["blockers"][0]["source"],
            "preparation"
        );
        assert_eq!(f.get(&history()).await["previous"], json!([]));
        let empty = f.get(&history().replace("desktop", "pending")).await;
        assert_eq!(
            empty,
            json!({"mission_id":M,"build_id":B,"slice_id":"pending",
            "current":null,"previous":[],"next_cursor":null})
        );
    }
    assert_eq!(before, std::fs::read(file).unwrap());
    assert_eq!(old, version());
}

#[tokio::test]
async fn scoped_misses_cursors_and_stable_deduplicated_history() {
    let f = Fixture::new();
    graph(&f.db, M, B);
    graph(&f.db, N, OTHER);
    worker(&f.db, OTHER, "desktop", N, "failed", Some("auth_required"));
    worker(&f.db, B, "api", F, "paused", None);
    f.check(5).await;
    f.error(&detail(N), 404, "attempt_not_found").await;
    f.error(
        &history().replace("desktop", "bad-v2"),
        404,
        "work_slice_not_found",
    )
    .await;
    f.error(&blockers().replace(M, &id()), 404, "mission_not_found")
        .await;
    let unknown = id();
    for cursor in [N, F, unknown.as_str()] {
        f.error(
            &format!("{}?cursor={cursor}", history()),
            400,
            "invalid_request",
        )
        .await;
    }
    worker(&f.db, B, "desktop", A, "interrupted", None);
    worker(&f.db, B, "desktop", R, "paused", None);
    bind(&f.db, "desktop", R);
    // Binding takes precedence over a different outstanding reservation.
    reserve(&f.db, "desktop", B, None);
    let first = f.get(&format!("{}?limit=1", history())).await;
    assert_eq!(first["current"]["attempt_id"], R);
    assert_eq!(first["previous"][0]["attempt_id"], B);
    assert_eq!(first["next_cursor"], B);
    let page = f.get(&format!("{}?cursor={B}&limit=1", history())).await;
    assert_eq!(page["current"], first["current"]);
    assert_eq!(page["previous"][0]["attempt_id"], A);
    assert_eq!(page["next_cursor"], Value::Null);
    assert_eq!(
        f.get(&format!("{}?cursor={R}", history())).await["previous"],
        json!([])
    );
    assert_eq!(
        f.get(&blockers()).await["blockers"][0]["code"],
        "worker_paused"
    );
}

#[tokio::test]
async fn default_page_has_twenty_five_and_cursor_is_last_emitted() {
    let f = Fixture::new();
    graph(&f.db, M, B);
    let mut ids: Vec<_> = (0..26).map(|_| id()).collect();
    for aid in &ids {
        worker(&f.db, B, "desktop", aid, "failed", Some("runtime_timeout"));
    }
    ids.sort();
    let page = f.get(&history()).await;
    assert_eq!(page["previous"].as_array().unwrap().len(), 25);
    assert_eq!(page["next_cursor"], ids[24]);
    let tail = f
        .get(&format!("{}?cursor={}&limit=100", history(), ids[24]))
        .await;
    assert_eq!(tail["previous"][0]["attempt_id"], ids[25]);
    assert_eq!(tail["next_cursor"], Value::Null);
}

#[tokio::test]
async fn exact_latest_operation_permission_redaction_and_normalized_errors() {
    let f = Fixture::new();
    graph(&f.db, M, B);
    failed(&f.db);
    let late = run(&f.db, A, 7, Some(SECRET));
    let early = run(&f.db, A, 2, Some("runtime_timeout"));
    legacy(&f.db, A, &late, Some("deny"));
    legacy(&f.db, A, &early, Some("allow"));
    worker(&f.db, B, "api", F, "running", None);
    let wrong = run(&f.db, F, 99, None);
    // The foreign keys individually hold, but this is NOT evidence for A.
    f.db.execute(
        "INSERT INTO worker_permissions VALUES(?,?,?,?,'allow',NULL)",
        params![id(), A, wrong, SECRET],
    )
    .unwrap();
    let result = f.get(&detail(A)).await;
    assert_eq!(
        result["latest_run"],
        json!({"generation":7,"dispatch":"not_dispatched",
                                           "error_code":"needs_attention"})
    );
    assert_eq!(result["latest_permission"], json!({"decision":"deny"}));
    assert_eq!(result["attempt"]["error_code"], "auth_required");
    f.db.execute(
        "UPDATE lifecycle_worker_attempts SET error_code=? WHERE attempt_id=?",
        [SECRET, A],
    )
    .unwrap();
    assert_eq!(
        f.get(&blockers()).await["blockers"][0]["code"],
        "needs_attention"
    );
}

#[tokio::test]
async fn blockers_require_current_journal_evidence_and_follow_graph_order() {
    let f = Fixture::new();
    graph(&f.db, M, B);
    failed(&f.db);
    worker(&f.db, B, "api", R, "interrupted", None);
    bind(&f.db, "api", R);
    let items = f.get(&blockers()).await;
    assert_eq!(items["blockers"][0]["slice_id"], "desktop");
    assert_eq!(items["blockers"][1]["code"], "resume_required");
    f.db.execute(
        "UPDATE lifecycle_worker_attempts SET state='completed' WHERE attempt_id=?",
        [A],
    )
    .unwrap();
    f.db.execute(
        "INSERT INTO lifecycle_completed_attempts VALUES(?,?)",
        params![A, "b".repeat(40)],
    )
    .unwrap();
    f.db.execute(
        "INSERT INTO lifecycle_leader_events VALUES(?,?,?,'integration_conflict',?)",
        params![id(), B, P, id()],
    )
    .unwrap();
    assert_eq!(
        f.get(&blockers()).await["blockers"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let journal = |state: &str| {
        f.db.execute(
            "INSERT INTO wi_operations(operation_id,build_id,slice_id,project_id,attempt_id,
                      evidence,state,error_code) VALUES(?,?,'desktop',?,?,?, ?,?)",
            params![
                id(),
                B,
                P,
                A,
                SECRET,
                state,
                (state == "conflict").then_some("integration_conflict")
            ],
        )
        .unwrap();
    };
    journal("conflict");
    let result = f.get(&blockers()).await;
    assert_eq!(
        result["blockers"][0],
        json!({"slice_id":"desktop","title":"Desktop Worker",
              "attempt_id":A,"source":"integration","code":"integration_conflict"})
    );
    f.db.execute(
        "INSERT INTO wi_retries SELECT ?,?,operation_id,?,? FROM wi_operations WHERE attempt_id=?",
        params![M, id(), "e".repeat(40), SECRET, A],
    )
    .unwrap();
    assert_eq!(f.get(&blockers()).await["blockers"][0]["slice_id"], "api");
    journal("checking");
    assert_eq!(f.get(&blockers()).await["blockers"][0]["slice_id"], "api");
    journal("conflict");
    f.db.execute(
        "INSERT INTO lifecycle_integrations VALUES(?,'desktop',?,?,?,?)",
        params![B, P, A, "a".repeat(40), "b".repeat(40)],
    )
    .unwrap();
    f.db.execute(
        "UPDATE lifecycle_worker_attempts SET state='cancelled' WHERE attempt_id=?",
        [R],
    )
    .unwrap();
    assert_eq!(f.get(&blockers()).await["blockers"], json!([]));
    assert_eq!(f.get(&detail(A)).await["attempt"]["integrated"], true);
}

#[tokio::test]
async fn permission_blockers_use_legacy_binding_or_the_live_v11_view_only() {
    let f = Fixture::new();
    graph(&f.db, M, B);
    worker(&f.db, B, "desktop", A, "waiting_permission", None);
    bind(&f.db, "desktop", A);
    let op = run(&f.db, A, 1, None);
    legacy(&f.db, A, &op, None);
    assert_eq!(
        f.get(&blockers()).await["blockers"][0]["code"],
        "permission_required"
    );
    assert_eq!(
        f.get(&detail(A)).await["latest_permission"],
        json!({"decision":null})
    );
    f.db.execute_batch(
        "UPDATE worker_permissions SET decision='deny';
        UPDATE lifecycle_worker_attempts SET state='running',version=2;
        UPDATE worker_control SET permission_id=NULL,checkpoint=NULL;",
    )
    .unwrap();
    assert_eq!(f.get(&blockers()).await["blockers"], json!([]));
    reserve(&f.db, "desktop", A, None);
    let op = run(&f.db, A, 2, None);
    f.db.execute("UPDATE worker_runs SET dispatch='dispatched',process_group=1234,reaped=0 WHERE operation_id=?",
                 [&op]).unwrap();
    f.db.execute("INSERT INTO worker_action_requests(
       permission_id,attempt_id,operation_id,action_sha256,context_sha256,summary,mode,
       selection_json,path,directory_id,base_commit,branch,round,phase_version,automatic)
       SELECT ?1,attempt_id,?2,?3,?3,?4,permission_mode,?5,path,directory_id,base_commit,branch,1,1,0
       FROM lifecycle_worker_attempts WHERE attempt_id=?6",
       params![id(),op,"d".repeat(64),SECRET,SELECTED,A]).unwrap();
    assert_eq!(
        f.get(&blockers()).await["blockers"][0]["source"],
        "permission"
    );
    assert_eq!(
        f.get(&detail(A)).await["latest_permission"],
        json!({"decision":null})
    );
    f.db.execute(
        "UPDATE worker_action_requests SET decision='allow',disposition='claimed'",
        [],
    )
    .unwrap();
    assert_eq!(f.get(&blockers()).await["blockers"], json!([]));
    assert_eq!(
        f.get(&detail(A)).await["latest_permission"],
        json!({"decision":"allow"})
    );
}

#[tokio::test]
async fn supplemental_slice_uses_frozen_selection_and_suppresses_superseded_holds() {
    let f = Fixture::new();
    graph(&f.db, M, B);
    let amendment = json!([{
        "id":"rework-2", "project_id":P, "title":"Revision",
        "objective":SECRET, "depends_on":["desktop"]
    }]);
    f.db.execute("UPDATE lifecycle_state SET round=2", [])
        .unwrap();
    f.db.execute(
        "INSERT INTO lifecycle_rework VALUES(?,2,?)",
        params![B, amendment.to_string()],
    )
    .unwrap();
    worker(
        &f.db,
        B,
        "rework-2",
        R,
        "needs_attention",
        Some("dirty_worktree"),
    );
    bind(&f.db, "rework-2", R);
    let mut frozen: Value = serde_json::from_str(SELECTED).unwrap();
    frozen["configuration"]["model"] = json!("provider/requested-model");
    f.db.execute(
        "UPDATE worker_control SET selection_json=? WHERE attempt_id=?",
        params![frozen.to_string(), R],
    )
    .unwrap();
    let result = f.get(&detail(R).replace("desktop", "rework-2")).await;
    assert_eq!(result["model"], "provider/requested-model");
    assert_eq!(result["agent_id"], "pi");
    assert_eq!(
        f.get(&blockers()).await["blockers"][0]["code"],
        "dirty_worktree"
    );
    f.db.execute(
        "UPDATE worker_control SET intent='retry' WHERE attempt_id=?",
        [R],
    )
    .unwrap();
    assert_eq!(f.get(&blockers()).await["blockers"], json!([]));
    f.db.execute("UPDATE lifecycle_rework SET graph_json='{}'", [])
        .unwrap();
    f.error(&blockers(), 503, "store_unavailable").await;
}

#[tokio::test]
async fn reject_malformed_routes_queries_and_methods_without_reading_the_store() {
    let f = Fixture::new();
    for tail in [
        "limit=0",
        "limit=-1",
        "limit=2.0",
        "limit=1&limit=2",
        "page=1",
        "cursor=bad",
        "cursor=",
        "limit=2&",
        "limit=1&&cursor=x",
    ] {
        f.error(&format!("{}?{tail}", history()), 400, "invalid_request")
            .await;
    }
    for url in [
        format!("{}?cursor={A}&cursor={A}", history()),
        format!("{}?limit=1", blockers()),
        format!("{}?x=1", detail(A)),
        history().replace("desktop", "a%2Fb"),
        history().replace("desktop", &"x".repeat(65)),
        history().replace(M, "not-a-uuid"),
        detail("abcdef01-1234-4000-ABCD-123456789abc"),
    ] {
        f.error(&url, 400, "invalid_request").await;
    }
    for path in [blockers(), history(), detail(A)] {
        for method in ["POST", "DELETE", "OPTIONS", "PATCH", "PUT"] {
            assert_eq!(
                f.request(method, &path, 405).await,
                json!({"code":"method_not_allowed"})
            );
        }
        f.request("HEAD", &path, 405).await;
    }
}

#[tokio::test]
async fn corrupt_evidence_is_unavailable_and_missing_file_is_not_created() {
    let f = Fixture::new();
    graph(&f.db, M, B);
    failed(&f.db);
    f.db.execute("UPDATE worker_control SET selection_json=?", [SECRET])
        .unwrap();
    f.error(&detail(A), 503, "store_unavailable").await;
    f.db.execute(
        "UPDATE worker_control SET selection_json=?",
        [SELECTED.replace("\"pi\"", "\"/private/path\"")],
    )
    .unwrap();
    f.error(&detail(A), 503, "store_unavailable").await;
    let file = f.root.join("host.sqlite3");
    std::fs::rename(&file, f.root.join("offline")).unwrap();
    f.error(&blockers(), 503, "store_unavailable").await;
    assert!(!file.exists());
}

#[tokio::test]
#[ignore = "run after the integration owner mounts the three routes in main.rs"]
async fn joined_host_one_project_pre_prompt_and_no_build() {
    let c = support::Case::new();
    {
        let db = Connection::open(c.database()).unwrap();
        seed(&db);
        graph(&db, M, B);
        failed(&db);
        // Hold the disposable Build away from Git audits, retries and provider dispatch.
        db.execute(
            "UPDATE build_authorizations SET state='interrupted',error='host_interrupted'",
            [],
        )
        .unwrap();
        db.execute("UPDATE lifecycle_state SET resume_required=1", [])
            .unwrap();
    }
    let host = c.start().await;
    assert_eq!(
        host.get(&blockers().replace(M, N)).await,
        json!({"mission_id":N,"build_id":null,"blockers":[]})
    );
    assert_eq!(host.get(&blockers()).await, cases()[1]["response_body"]);
    assert_eq!(host.get(&history()).await["current"]["attempt_id"], A);
    let body = host.get(&detail(A)).await;
    assert_eq!(body["attempt"]["error_code"], "auth_required");
    assert_eq!(body["latest_run"], Value::Null);
    assert!(c.prompts().is_empty());
    host.stop().await;
}
