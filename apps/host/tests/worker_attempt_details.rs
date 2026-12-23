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
#[path = "../src/workers/execution/mod.rs"]
mod worker_execution;
#[path = "../src/missions/integration/mod.rs"]
mod worker_integration;
#[path = "../src/workers/contract/mod.rs"]
mod worker_runtime_contract;

#[allow(dead_code, reason = "Standalone tests mount selected Host modules")]
#[path = "../src/db/shared.rs"]
mod db;
use harnesses::catalog;
use reylo::sqlx;
use serde_json::{Value, json};
use worker_attempt_details_fixtures::*;

#[tokio::test]
async fn frozen_cases_and_retry_keep_pre_prompt_failure_on_its_own_id() {
    let f = Fixture::new().await;
    f.check(0).await;
    f.error(&history(), 404, "work_slice_not_found").await;
    graph(&f.db, M, B).await;
    failed(&f.db).await;
    f.check(1).await;
    let first = f.get(&detail(A)).await;
    assert!(first["latest_run"].is_null());
    assert_eq!(first["attempt"]["error_code"], "auth_required");
    run(&f.db, A, 1, Some("auth_required")).await;
    f.check(2).await;
    sqlx::query("DELETE FROM slice_attempts WHERE attempt_id=?")
        .bind(A)
        .execute(&f.db)
        .await
        .unwrap();
    reserve(&f.db, "desktop", R, None).await;
    worker(&f.db, B, "desktop", R, "running", None).await;
    bind(&f.db, "desktop", R).await;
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
    let f = Fixture::new().await;
    graph(&f.db, M, B).await;
    reserve(&f.db, "desktop", F, Some("preparation_failed")).await;
    let file = f.root.join("host.sqlite3");
    let before = std::fs::read(&file).unwrap();
    let version = || async {
        sqlx::query_scalar::<_, i64>("PRAGMA data_version")
            .fetch_one(&f.db)
            .await
            .unwrap()
    };
    let old = version().await;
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
    assert_eq!(old, version().await);
}

#[tokio::test]
async fn scoped_misses_cursors_and_stable_deduplicated_history() {
    let f = Fixture::new().await;
    graph(&f.db, M, B).await;
    graph(&f.db, N, OTHER).await;
    worker(&f.db, OTHER, "desktop", N, "failed", Some("auth_required")).await;
    worker(&f.db, B, "api", F, "paused", None).await;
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
    worker(&f.db, B, "desktop", A, "interrupted", None).await;
    worker(&f.db, B, "desktop", R, "paused", None).await;
    bind(&f.db, "desktop", R).await;
    // Binding takes precedence over a different outstanding reservation.
    reserve(&f.db, "desktop", B, None).await;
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
    let f = Fixture::new().await;
    graph(&f.db, M, B).await;
    let mut ids: Vec<_> = (0..26).map(|_| id()).collect();
    for aid in &ids {
        worker(&f.db, B, "desktop", aid, "failed", Some("runtime_timeout")).await;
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
    let f = Fixture::new().await;
    graph(&f.db, M, B).await;
    failed(&f.db).await;
    let late = run(&f.db, A, 7, Some(SECRET)).await;
    let early = run(&f.db, A, 2, Some("runtime_timeout")).await;
    legacy(&f.db, A, &late, Some("deny")).await;
    legacy(&f.db, A, &early, Some("allow")).await;
    worker(&f.db, B, "api", F, "running", None).await;
    let wrong = run(&f.db, F, 99, None).await;
    // The foreign keys individually hold, but this is NOT evidence for A.
    sqlx::query("INSERT INTO worker_permissions VALUES(?,?,?,?,'allow',NULL)")
        .bind(id())
        .bind(A)
        .bind(wrong)
        .bind(SECRET)
        .execute(&f.db)
        .await
        .unwrap();
    let result = f.get(&detail(A)).await;
    assert_eq!(
        result["latest_run"],
        json!({"generation":7,"dispatch":"not_dispatched",
                                           "error_code":"needs_attention"})
    );
    assert_eq!(result["latest_permission"], json!({"decision":"deny"}));
    assert_eq!(result["attempt"]["error_code"], "auth_required");
    sqlx::query("UPDATE lifecycle_worker_attempts SET error_code=? WHERE attempt_id=?")
        .bind(SECRET)
        .bind(A)
        .execute(&f.db)
        .await
        .unwrap();
    assert_eq!(
        f.get(&blockers()).await["blockers"][0]["code"],
        "needs_attention"
    );
}

#[tokio::test]
async fn blockers_require_current_journal_evidence_and_follow_graph_order() {
    let f = Fixture::new().await;
    graph(&f.db, M, B).await;
    failed(&f.db).await;
    worker(&f.db, B, "api", R, "interrupted", None).await;
    bind(&f.db, "api", R).await;
    let items = f.get(&blockers()).await;
    assert_eq!(items["blockers"][0]["slice_id"], "desktop");
    assert_eq!(items["blockers"][1]["code"], "resume_required");
    sqlx::query("UPDATE lifecycle_worker_attempts SET state='completed' WHERE attempt_id=?")
        .bind(A)
        .execute(&f.db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lifecycle_completed_attempts VALUES(?,?)")
        .bind(A)
        .bind("b".repeat(40))
        .execute(&f.db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lifecycle_leader_events VALUES(?,?,?,'integration_conflict',?)")
        .bind(id())
        .bind(B)
        .bind(P)
        .bind(id())
        .execute(&f.db)
        .await
        .unwrap();
    assert_eq!(
        f.get(&blockers()).await["blockers"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let journal = async |state: &str| {
        sqlx::query(
            "INSERT INTO wi_operations(operation_id,build_id,slice_id,project_id,attempt_id,
                      evidence,state,error_code) VALUES(?,?,'desktop',?,?,?, ?,?)",
        )
        .bind(id())
        .bind(B)
        .bind(P)
        .bind(A)
        .bind(SECRET)
        .bind(state)
        .bind((state == "conflict").then_some("integration_conflict"))
        .execute(&f.db)
        .await
        .unwrap();
    };
    journal("conflict").await;
    let result = f.get(&blockers()).await;
    assert_eq!(
        result["blockers"][0],
        json!({"slice_id":"desktop","title":"Desktop Worker",
              "attempt_id":A,"source":"integration","code":"integration_conflict"})
    );
    sqlx::query(
        "INSERT INTO wi_retries SELECT ?,?,operation_id,?,? FROM wi_operations WHERE attempt_id=?",
    )
    .bind(M)
    .bind(id())
    .bind("e".repeat(40))
    .bind(SECRET)
    .bind(A)
    .execute(&f.db)
    .await
    .unwrap();
    assert_eq!(f.get(&blockers()).await["blockers"][0]["slice_id"], "api");
    journal("checking").await;
    assert_eq!(f.get(&blockers()).await["blockers"][0]["slice_id"], "api");
    journal("conflict").await;
    sqlx::query("INSERT INTO lifecycle_integrations VALUES(?,'desktop',?,?,?,?)")
        .bind(B)
        .bind(P)
        .bind(A)
        .bind("a".repeat(40))
        .bind("b".repeat(40))
        .execute(&f.db)
        .await
        .unwrap();
    sqlx::query("UPDATE lifecycle_worker_attempts SET state='cancelled' WHERE attempt_id=?")
        .bind(R)
        .execute(&f.db)
        .await
        .unwrap();
    assert_eq!(f.get(&blockers()).await["blockers"], json!([]));
    assert_eq!(f.get(&detail(A)).await["attempt"]["integrated"], true);
}

#[tokio::test]
async fn permission_blockers_use_legacy_binding_or_the_live_v11_view_only() {
    let f = Fixture::new().await;
    graph(&f.db, M, B).await;
    worker(&f.db, B, "desktop", A, "waiting_permission", None).await;
    bind(&f.db, "desktop", A).await;
    let op = run(&f.db, A, 1, None).await;
    legacy(&f.db, A, &op, None).await;
    assert_eq!(
        f.get(&blockers()).await["blockers"][0]["code"],
        "permission_required"
    );
    assert_eq!(
        f.get(&detail(A)).await["latest_permission"],
        json!({"decision":null})
    );
    sqlx::raw_sql(
        "UPDATE worker_permissions SET decision='deny';
        UPDATE lifecycle_worker_attempts SET state='running',version=2;
        UPDATE worker_control SET permission_id=NULL,checkpoint=NULL;",
    )
    .execute(&f.db)
    .await
    .unwrap();
    assert_eq!(f.get(&blockers()).await["blockers"], json!([]));
    reserve(&f.db, "desktop", A, None).await;
    let op = run(&f.db, A, 2, None).await;
    sqlx::query("UPDATE worker_runs SET dispatch='dispatched',process_group=1234,reaped=0 WHERE operation_id=?")
    .bind(&op)
    .execute(&f.db).await.unwrap();
    sqlx::query("INSERT INTO worker_action_requests(
       permission_id,attempt_id,operation_id,action_sha256,context_sha256,summary,mode,
       selection_json,path,directory_id,base_commit,branch,round,phase_version,automatic)
       SELECT ?1,attempt_id,?2,?3,?3,?4,permission_mode,?5,path,directory_id,base_commit,branch,1,1,0
       FROM lifecycle_worker_attempts WHERE attempt_id=?6")
    .bind(id())
    .bind(&op)
    .bind("d".repeat(64))
    .bind(SECRET)
    .bind(SELECTED)
    .bind(A)
    .execute(&f.db).await.unwrap();
    assert_eq!(
        f.get(&blockers()).await["blockers"][0]["source"],
        "permission"
    );
    assert_eq!(
        f.get(&detail(A)).await["latest_permission"],
        json!({"decision":null})
    );
    sqlx::query("UPDATE worker_action_requests SET decision='allow',disposition='claimed'")
        .execute(&f.db)
        .await
        .unwrap();
    assert_eq!(f.get(&blockers()).await["blockers"], json!([]));
    assert_eq!(
        f.get(&detail(A)).await["latest_permission"],
        json!({"decision":"allow"})
    );
}

#[tokio::test]
async fn supplemental_slice_uses_frozen_selection_and_suppresses_superseded_holds() {
    let f = Fixture::new().await;
    graph(&f.db, M, B).await;
    let amendment = json!([{
        "id":"rework-2", "project_id":P, "title":"Revision",
        "objective":SECRET, "depends_on":["desktop"]
    }]);
    sqlx::query("UPDATE lifecycle_state SET round=2")
        .execute(&f.db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lifecycle_rework VALUES(?,2,?)")
        .bind(B)
        .bind(amendment.to_string())
        .execute(&f.db)
        .await
        .unwrap();
    let mut frozen: Value = serde_json::from_str(SELECTED).unwrap();
    frozen["configuration"]["model"] = json!("provider/requested-model");
    worker_with_selection(
        &f.db,
        B,
        "rework-2",
        R,
        "needs_attention",
        Some("dirty_worktree"),
        &frozen.to_string(),
    )
    .await;
    bind(&f.db, "rework-2", R).await;
    let result = f.get(&detail(R).replace("desktop", "rework-2")).await;
    assert_eq!(result["model"], "provider/requested-model");
    assert_eq!(result["agent_id"], "pi");
    assert_eq!(
        f.get(&blockers()).await["blockers"][0]["code"],
        "dirty_worktree"
    );
    sqlx::query("UPDATE worker_control SET intent='retry' WHERE attempt_id=?")
        .bind(R)
        .execute(&f.db)
        .await
        .unwrap();
    assert_eq!(f.get(&blockers()).await["blockers"], json!([]));
    sqlx::query("UPDATE lifecycle_rework SET graph_json='{}'")
        .execute(&f.db)
        .await
        .unwrap();
    f.error(&blockers(), 503, "store_unavailable").await;
}

#[tokio::test]
async fn reject_malformed_routes_queries_and_methods_without_reading_the_store() {
    let f = Fixture::new().await;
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
    let f = Fixture::new().await;
    graph(&f.db, M, B).await;
    failed(&f.db).await;
    // Simulate corrupt stored evidence that normal writes cannot produce.
    sqlx::query("DROP TRIGGER worker_selection_immutable")
        .execute(&f.db)
        .await
        .unwrap();
    sqlx::query("UPDATE worker_control SET selection_json=?")
        .bind(SECRET)
        .execute(&f.db)
        .await
        .unwrap();
    f.error(&detail(A), 503, "store_unavailable").await;
    sqlx::query("UPDATE worker_control SET selection_json=?")
        .bind(SELECTED.replace("\"pi\"", "\"/private/path\""))
        .execute(&f.db)
        .await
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
        let db = migrated(&c.database()).await;
        seed(&db).await;
        graph(&db, M, B).await;
        failed(&db).await;
        // Hold the disposable Build away from Git audits, retries and provider dispatch.
        sqlx::query("UPDATE build_authorizations SET state='interrupted',error='host_interrupted'")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("UPDATE lifecycle_state SET resume_required=1")
            .execute(&db)
            .await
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
