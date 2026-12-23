//! Standalone Axum + the real accepted graph and v13 schemas. No active Worker required.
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
#[path = "../src/workers/chat/mod.rs"]
mod worker_chat;
mod worker_chat_fixtures;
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
use reylo::sqlx::{self, ConnectOptions as _, Connection as _, sqlite::SqliteConnectOptions};
use serde_json::{Value, json};
use worker_chat_fixtures::*;

#[tokio::test]
async fn handoff_returns_the_frozen_assignment_and_reference_for_the_owned_attempt() {
    let f = Fixture::prepared().await;
    let uri = format!("{}/handoff?attempt_id={A}", chat());
    assert!(f.get(&uri).await["handoff"].is_null());
    let slice = json!({
        "id": "api", "project_id": P, "title": "Original assignment",
        "objective": "Keep the approved behavior", "depends_on": ["desktop"]
    });
    let requirements =
        json!({"constraints": [], "acceptance_criteria": ["Preserve the API reply"]});
    sqlx::query(
        "INSERT INTO worker_handoffs
         SELECT ?1,?2,specification,?3 FROM build_authorizations WHERE build_id=?4",
    )
    .bind(A)
    .bind(slice.to_string())
    .bind(requirements.to_string())
    .bind(B)
    .execute(&f.db)
    .await
    .unwrap();
    use builds::reference_delivery::fixtures as references;
    sqlx::raw_sql(references::SCHEMA)
        .execute(&f.db)
        .await
        .unwrap();
    let mut conn = f.db.acquire().await.unwrap();
    let reference = references::insert_sqlx(
        &mut conn,
        M,
        0,
        json!({"id":"acceptance","purpose":"acceptance_criteria","audience_project_ids":[],
               "source":{"kind":"mission","name":"acceptance.md"}}),
        "The original approved content",
    )
    .await;
    drop(conn);
    let handoff = &f.get(&uri).await["handoff"];
    assert_eq!(handoff["objective"], slice["objective"]);
    assert_eq!(handoff["depends_on"], slice["depends_on"]);
    assert_eq!(handoff["requirements"], requirements);
    assert_eq!(handoff["references"], json!([reference]));
    assert!(handoff.get("worker").is_none());
    let foreign = format!(
        "{}/handoff?attempt_id={A}",
        chat().replace("/api/", "/desktop/")
    );
    assert_eq!(
        f.request("GET", &foreign, "", "").await,
        error(404, "attempt_not_found")
    );
}

#[tokio::test]
async fn frozen_initial_and_running_replies_are_snapshots_not_new_messages() {
    let f = Fixture::new().await;
    f.check(0).await;
    reserve(&f.db, "api", A, None).await;
    let reservation = f.get(&chat()).await;
    assert_eq!(reservation["attempt_id"], A);
    assert_eq!(reservation["can_send"], false);
    assert_eq!(
        f.post("messages", send(A, R, "too early")).await,
        error(409, "stale_attempt")
    );
    worker(&f.db, B, "api", A, "prepared", None).await;
    bind(&f.db, "api", A).await;
    f.original().await;
    f.check(1).await;
    let file = f.root.join("host.sqlite3");
    let before = std::fs::read(&file).unwrap();
    let version = f.count("PRAGMA data_version").await;
    f.check(1).await;
    assert_eq!(before, std::fs::read(&file).unwrap());
    assert_eq!(version, f.count("PRAGMA data_version").await);
    assert_eq!(
        f.count("SELECT count(*) FROM worker_chat_attempts").await,
        0
    );

    let f = Fixture::prepared().await;
    f.run(2, "", true).await;
    assert_eq!(f.get(&chat()).await["replies"][0]["text"], "");
    f.check(2).await;
    f.check(4).await;
    f.batch("UPDATE worker_runs SET output='The previous check failed.',reaped=1")
        .await;
    let op = f.run(4, "I ran the targeted check.", true).await;
    f.claim(&op, "dispatching").await;
    f.check(9).await;
    f.batch("UPDATE worker_runs SET output=output||' All passed.' WHERE generation=4")
        .await;
    let page = f.get(&format!("{}?after_reply=2", chat())).await;
    assert_eq!(page["replies"].as_array().unwrap().len(), 1);
    assert_eq!(page["replies"][0]["generation"], 4);
    assert_eq!(
        page["replies"][0]["text"],
        "I ran the targeted check. All passed."
    );
    f.batch(
        "UPDATE worker_runs SET reaped=1;
         UPDATE lifecycle_worker_attempts SET state='prepared',version=5;
         UPDATE worker_control SET safe=1;
         UPDATE worker_chat_attempts SET clean_oid=lower(hex(zeroblob(20)));",
    )
    .await;
    f.claim(&op, "replied").await;
    f.check(3).await;
    assert_eq!(f.get(&chat()).await["can_send"], true);
    assert_eq!(f.post("messages", send(A, F, "next")).await.0, 202);
}

#[tokio::test]
async fn tool_activity_belongs_to_the_original_reply_after_reopen() {
    let mut f = Fixture::prepared().await;
    let older = f.run(2, "Edited the file.", false).await;
    let current = f.run(4, "Running the check.", true).await;
    f.batch(include_str!("fixtures/schema/worker-activity.sql"))
        .await;
    f.batch(
        "INSERT INTO worker_activity_runs SELECT operation_id,1000,9000 FROM worker_runs WHERE generation=2;
         INSERT INTO worker_activity_runs SELECT operation_id,10000,NULL FROM worker_runs WHERE generation=4;",
    )
    .await;
    sqlx::query(
        "INSERT INTO worker_activity_tools VALUES(?1,2,'edit','src/main.rs','completed'),(?1,1,'read','src/main.rs','completed'),(?2,1,'command',NULL,'running')",
    )
    .bind(&older)
    .bind(&current)
    .execute(&f.db)
    .await
    .unwrap();

    let before = f.get(&chat()).await;
    assert_eq!(
        before["replies"][0]["activity"],
        json!({
            "started_ms":1000,"ended_ms":9000,"truncated":false,
            "calls":[{"ordinal":1,"kind":"read","path":"src/main.rs","status":"completed"},
                     {"ordinal":2,"kind":"edit","path":"src/main.rs","status":"completed"}]
        })
    );
    assert_eq!(
        before["replies"][1]["activity"]["calls"][0]["status"],
        "running"
    );
    f.batch("UPDATE lifecycle_worker_attempts SET state='prepared',version=5")
        .await;
    f.db.close().await;
    f.db = connect(&f.root.join("host.sqlite3")).await;
    f.app = worker_chat::router(f.root.clone());
    let reopened = f.get(&chat()).await;
    assert_eq!(reopened["replies"][0], before["replies"][0]);
    assert_eq!(
        reopened["replies"][1]["activity"]["calls"][0]["status"],
        "interrupted"
    );
    assert!(reopened["replies"][1]["activity"]["ended_ms"].is_null());
}

#[tokio::test]
async fn history_is_scoped_and_replays_survive_retry_and_reopen() {
    let mut f = Fixture::prepared().await;
    f.original().await;
    f.check(2).await;
    f.batch(
        "UPDATE worker_chat_attempts SET state='closed';
         UPDATE worker_chat_messages SET status='undelivered';",
    )
    .await;
    f.retry().await;
    f.db.close().await;
    f.db = connect(&f.root.join("host.sqlite3")).await;
    f.app = worker_chat::router(f.root.clone());
    f.check(5).await;
    f.check(4).await;
    let first = cases()[2]["request_body"].clone();
    let (status, replay) = f.post("messages", first).await;
    assert_eq!(status, 200);
    assert_eq!(replay, cases()[5]["response_body"]["messages"][0]);
    let current = f.get(&chat()).await;
    assert_eq!(current["attempt_id"], OTHER);
    assert_eq!(current["messages"], json!([]));
    assert_eq!(current["replies"], json!([]));
    assert_eq!(f.post("messages", send(OTHER, R, "new")).await.0, 202);
    for cursor in ["after_reply=2", "after_message=1"] {
        assert_eq!(
            f.request("GET", &format!("{}?{cursor}", chat()), "", "")
                .await,
            error(400, "invalid_request")
        );
    }
    let f = Fixture::prepared().await;
    f.retry().await;
    f.check(6).await;
    reserve(&f.db, "desktop", P, None).await;
    worker(&f.db, B, "desktop", P, "prepared", None).await;
    bind(&f.db, "desktop", P).await;
    f.check(10).await;
    graph(&f.db, N, F).await;
    worker(&f.db, F, "api", R, "failed", Some(SECRET)).await;
    for foreign in [P, R] {
        assert_eq!(
            f.post("messages", send(foreign, F, "new")).await,
            error(404, "attempt_not_found")
        );
        assert_eq!(
            f.post("finish", json!({"request_id":F, "attempt_id":foreign}))
                .await,
            error(404, "attempt_not_found")
        );
        assert_eq!(
            f.request("GET", &format!("{}?attempt_id={foreign}", chat()), "", "")
                .await,
            error(404, "attempt_not_found")
        );
    }
}

#[tokio::test]
async fn independent_pages_are_bounded_and_uncertain_partial_text_is_retained() {
    let f = Fixture::prepared().await;
    f.original().await;
    f.check(2).await;
    let op = f.run(4, "partial", true).await;
    f.claim(&op, "dispatching").await;
    assert_eq!(f.post("messages", send(A, F, "last")).await.0, 202);
    f.batch(
        "UPDATE worker_chat_messages SET status=CASE WHEN seq=1 THEN 'uncertain' ELSE 'undelivered' END;
         UPDATE worker_chat_attempts SET state='closed';
         UPDATE lifecycle_worker_attempts SET state='needs_attention';",
    )
    .await;
    sqlx::query("UPDATE worker_runs SET error_code=? WHERE generation=4")
        .bind(SECRET)
        .execute(&f.db)
        .await
        .unwrap();
    let first = f.get(&format!("{}?limit=1", chat())).await;
    assert_eq!(first["next_message_cursor"], 1);
    assert_eq!(first["next_reply_cursor"], 2);
    assert_eq!(first["messages"][0]["status"], "uncertain");
    assert_eq!(first["messages"][0]["reply_generation"], 4);
    assert_eq!(first["replies"][0]["message_sequence"], Value::Null);
    let second = f
        .get(&format!("{}?limit=1&after_message=1&after_reply=2", chat()))
        .await;
    assert_eq!(second["messages"][0]["status"], "undelivered");
    assert_eq!(second["messages"][0]["text"], "last");
    assert_eq!(second["next_message_cursor"], Value::Null);
    assert_eq!(second["next_reply_cursor"], Value::Null);
    assert_eq!(
        second["replies"],
        json!([{"generation":4,"message_sequence":1,"operation_id":op,
        "text":"partial","running":false,"error_code":"needs_attention"}])
    );
    assert_eq!(second["can_send"], false);
}

#[tokio::test]
async fn concurrent_sends_replay_and_dispatching_counts_toward_eight() {
    let f = Fixture::prepared().await;
    let (a, b) = tokio::join!(
        f.post("messages", send(A, R, "one")),
        f.post("messages", send(A, F, "two"))
    );
    assert_eq!((a.0, b.0), (202, 202));
    assert_ne!(a.1["sequence"], b.1["sequence"]);
    let (a, b) = tokio::join!(
        f.post("messages", send(A, N, "same")),
        f.post("messages", send(A, N, "same"))
    );
    assert!(matches!((a.0, b.0), (202, 200) | (200, 202)));
    assert_eq!(a.1, b.1);
    let op = f.run(2, "", true).await;
    f.claim(&op, "dispatching").await;
    for _ in 0..4 {
        assert_eq!(f.post("messages", send(A, &id(), "more")).await.0, 202);
    }
    let (a, b) = tokio::join!(
        f.post("messages", send(A, &id(), "eight")),
        f.post("messages", send(A, &id(), "nine"))
    );
    assert!(matches!((a.0, b.0), (202, 409) | (409, 202)));
    assert_eq!(if a.0 == 409 { a } else { b }, error(409, "queue_full"));
    assert_eq!(f.get(&chat()).await["can_send"], false);
    assert_eq!(f.post("messages", send(A, N, "same")).await.0, 200);
    f.check(7).await;
    assert_eq!(
        f.count("SELECT count(*) FROM worker_chat_messages").await,
        8
    );
}

#[tokio::test]
async fn finish_seals_without_cancelling_or_releasing_a_permission() {
    let f = Fixture::prepared().await;
    assert_eq!(f.post("finish", finish()).await, error(409, "chat_closed"));
    let op = f.run(2, "waiting", false).await;
    f.batch("UPDATE lifecycle_worker_attempts SET state='waiting_permission'")
        .await;
    assert_eq!(f.get(&chat()).await["can_send"], false);
    legacy(&f.db, A, &op, None).await;
    assert_eq!(f.get(&chat()).await["can_send"], true);
    assert_eq!(f.post("messages", send(A, N, "continue?")).await.0, 202);
    f.check(7).await;
    f.check(8).await;
    assert_eq!(
        f.count("SELECT count(*) FROM worker_permissions WHERE decision IS NULL")
            .await,
        1
    );
    assert_eq!(
        f.count(
            "SELECT count(*) FROM worker_control WHERE intent IS NULL AND checkpoint IS NOT NULL"
        )
        .await,
        1
    );
    f.retry().await;
    assert_eq!(f.post("finish", finish()).await, (200, finish()));
    assert_eq!(
        f.count("SELECT count(*) FROM worker_chat_finish_requests")
            .await,
        1
    );
    assert_eq!(
        f.count("SELECT count(*) FROM worker_chat_messages WHERE status='queued'")
            .await,
        1
    );
}

#[tokio::test]
async fn finish_and_completion_each_linearize_with_send() {
    let f = Fixture::prepared().await;
    f.check(2).await;
    let (closed, send_result) = tokio::join!(
        f.post("finish", finish()),
        f.post("messages", send(A, N, "concurrent"))
    );
    assert_eq!(closed, (202, finish()));
    if send_result.0 != 202 {
        assert_eq!(send_result, error(409, "chat_closed"));
    }
    let expected = if send_result.0 == 202 { 2 } else { 1 };
    assert_eq!(
        f.count("SELECT count(*) FROM worker_chat_messages").await,
        expected
    );
    assert_eq!(f.get(&chat()).await["chat_state"], "closing");
    assert_eq!(
        f.post("messages", send(A, B, "late")).await,
        error(409, "chat_closed")
    );

    let f = Fixture::prepared().await;
    f.run(2, "done", true).await;
    let path = f.root.join("host.sqlite3");
    let completion = tokio::spawn(async move {
        let mut db = SqliteConnectOptions::new()
            .filename(path)
            .busy_timeout(std::time::Duration::from_secs(5))
            .connect()
            .await
            .unwrap();
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let won = sqlx::query(
            "INSERT INTO lifecycle_completed_attempts SELECT ?,?
             WHERE NOT EXISTS(SELECT 1 FROM worker_chat_attempts WHERE attempt_id=?)",
        )
        .bind(A)
        .bind("a".repeat(40))
        .bind(A)
        .execute(&mut *tx)
        .await
        .unwrap()
        .rows_affected();
        if won == 1 {
            sqlx::raw_sql(
                "UPDATE lifecycle_worker_attempts SET state='completed';
                 UPDATE worker_runs SET reaped=1",
            )
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
        won
    });
    let sent = f.post("messages", send(A, F, "racing")).await;
    let won = completion.await.unwrap();
    if won == 1 {
        assert_eq!(sent, error(409, "stale_attempt"));
    } else {
        assert_eq!(sent.0, 202);
    }
    assert_eq!(
        f.count("SELECT count(*) FROM worker_chat_messages").await,
        (1 - won) as i64
    );
}

#[tokio::test]
async fn strict_http_boundaries_and_utf8_byte_budget() {
    let f = Fixture::prepared().await;
    for field in [
        "limit=0",
        "limit=26",
        "after_reply=1",
        "after_message=1",
        "limit=1&limit=2",
        "attempt_id=x",
        "after_reply=-1",
        "after_message=9007199254740992",
        "x=0",
        "after_reply=0&after_reply=0",
        "after_message=",
        "limit=+2",
        "limit=2&",
    ] {
        assert_eq!(
            f.request("GET", &format!("{}?{field}", chat()), "", "")
                .await,
            error(400, "invalid_request")
        );
    }
    for path in [
        chat().replace(M, "bad"),
        chat().replace("api", "%20"),
        chat().replace("api", &"a".repeat(65)),
    ] {
        assert_eq!(
            f.request("GET", &path, "", "").await,
            error(400, "invalid_request")
        );
    }
    for (path, code) in [
        (chat().replace(M, OTHER), "mission_not_found"),
        (chat().replace("api", "absent"), "work_slice_not_found"),
    ] {
        assert_eq!(f.request("GET", &path, "", "").await, error(404, code));
    }
    let url = format!("{}/messages", chat());
    for text in ["", "\t\n ", "x\0y", &"é".repeat(4097)] {
        assert_eq!(
            f.post("messages", send(A, R, text)).await,
            error(400, "invalid_request")
        );
    }
    let upper = "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA";
    for bad in [
        serde_json::to_string(&[R, A, "text"]).unwrap(),
        format!(r#"{{"attempt_id":"{A}","request_id":"{R}","text":"ok","text":"ok"}}"#),
        json!({"attempt_id":A,"request_id":R,"text":"ok","extra":false}).to_string(),
        send(A, upper, "text").to_string(),
        send(upper, R, "text").to_string(),
        format!("{}{}", " ".repeat(16384), send(A, R, "text")),
        "{".to_owned(),
    ] {
        assert_eq!(
            f.request("POST", &url, "application/json", bad).await,
            error(400, "invalid_request")
        );
    }
    assert_eq!(
        f.post("finish", send(A, R, "extra")).await,
        error(400, "invalid_request")
    );
    assert_eq!(
        f.request("POST", &url, "text/plain", send(A, R, "ok").to_string())
            .await,
        error(400, "invalid_request")
    );
    assert_eq!(
        f.post("messages?limit=2", send(A, R, "ok")).await,
        error(400, "invalid_request")
    );
    assert_eq!(
        f.request("GET", &url, "", "").await,
        error(405, "method_not_allowed")
    );
    assert_eq!(f.request("HEAD", &chat(), "", "").await.0, 405);
    assert_eq!(
        f.count("SELECT count(*) FROM worker_chat_attempts").await,
        0
    );
    let text = format!(" {}\n", "é".repeat(4095));
    let (status, body) = f.post("messages", send(A, R, &text)).await;
    assert_eq!(status, 202);
    assert_eq!(body["text"], text);
}

#[tokio::test]
async fn authority_is_shared_by_get_send_and_finish_and_write_failures_roll_back() {
    let f = Fixture::prepared().await;
    f.batch("CREATE TRIGGER fail_message BEFORE INSERT ON worker_chat_messages BEGIN SELECT RAISE(ABORT,'fail'); END;")
        .await;
    assert_eq!(
        f.post("messages", send(A, R, "hi")).await,
        error(503, "store_unavailable")
    );
    assert_eq!(
        f.count("SELECT count(*) FROM worker_chat_attempts").await,
        0
    );
    f.batch("DROP TRIGGER fail_message").await;
    f.check(2).await;
    f.batch("CREATE TRIGGER fail_finish BEFORE INSERT ON worker_chat_finish_requests BEGIN SELECT RAISE(ABORT,'fail'); END;")
        .await;
    assert_eq!(
        f.post("finish", finish()).await,
        error(503, "store_unavailable")
    );
    assert_eq!(f.get(&chat()).await["chat_state"], "open");
    f.batch("DROP TRIGGER fail_finish").await;
    for change in [
        "UPDATE lifecycle_state SET resume_required=1",
        "UPDATE lifecycle_state SET phase='verify'",
        "UPDATE worker_control SET intent='cancel'",
        "UPDATE worker_control SET safe=0",
        "UPDATE lifecycle_worker_attempts SET state='failed'",
        "UPDATE lifecycle_worker_attempts SET state='completed'",
        "UPDATE lifecycle_worker_attempts SET state='interrupted'",
        "UPDATE lifecycle_worker_attempts SET state='paused'",
        "UPDATE worker_modes SET mode='full_access'",
        "UPDATE slice_attempts SET path='/moved'",
        "UPDATE projects SET root_path='/moved'",
        "UPDATE specify_revisions SET content='{\"markdown\":\"different\",\"projects\":[]}'",
        "INSERT INTO lifecycle_completed_attempts SELECT attempt_id,base_commit FROM lifecycle_worker_attempts",
        "DELETE FROM lifecycle_current_workers",
    ] {
        let f = Fixture::prepared().await;
        f.check(2).await;
        f.batch(change).await;
        assert_eq!(f.get(&chat()).await["can_send"], false, "{change}");
        assert_eq!(
            f.post("messages", send(A, F, "late")).await,
            error(409, "stale_attempt"),
            "{change}"
        );
        assert_eq!(
            f.post("finish", finish()).await,
            error(409, "stale_attempt"),
            "{change}"
        );
        assert_eq!(
            f.post("messages", cases()[2]["request_body"].clone())
                .await
                .0,
            200
        );
    }
}

#[tokio::test]
async fn v12_output_survives_upgrade_and_live_authority_tracks_generation() {
    let f = Fixture::v12().await;
    reserve(&f.db, "api", A, None).await;
    worker(&f.db, B, "api", A, "prepared", None).await;
    bind(&f.db, "api", A).await;
    f.original().await;
    f.migrate().await;
    f.check(1).await;
    f.run(4, "", true).await;
    f.batch(
        "UPDATE lifecycle_worker_attempts SET state='starting';
         UPDATE worker_runs SET dispatch='not_dispatched' WHERE generation=4;
         UPDATE worker_control SET safe=1;",
    )
    .await;
    f.check(2).await;
    f.batch(
        "UPDATE lifecycle_worker_attempts SET state='running';
         UPDATE worker_control SET safe=0;
         UPDATE worker_runs SET dispatch='unknown' WHERE generation=4;",
    )
    .await;
    assert_eq!(f.get(&chat()).await["can_send"], true);
    f.batch("UPDATE lifecycle_worker_attempts SET version=5")
        .await;
    assert_eq!(f.get(&chat()).await["can_send"], false);
    assert_eq!(
        f.post("messages", send(A, F, "wrong generation")).await,
        error(409, "stale_attempt")
    );
    f.batch(
        "UPDATE worker_runs SET dispatch='not_dispatched',reaped=1,error_code='host_interrupted'
           WHERE generation=4;
         UPDATE lifecycle_worker_attempts SET state='interrupted',error_code='host_interrupted';
         UPDATE worker_control SET safe=1;
         UPDATE lifecycle_state SET resume_required=1;",
    )
    .await;
    assert_eq!(f.get(&chat()).await["can_send"], false);
    // Simulate the executor's promotion only after explicit Resume All.
    f.batch(
        "UPDATE lifecycle_worker_attempts SET state='prepared',error_code=NULL;
         UPDATE lifecycle_state SET resume_required=0;",
    )
    .await;
    assert_eq!(f.get(&chat()).await["can_send"], true);
    assert_eq!(
        f.get(&chat()).await["replies"][1]["error_code"],
        "host_interrupted"
    );
    assert_eq!(
        f.count("SELECT count(*) FROM pragma_foreign_key_check")
            .await,
        0
    );
}

#[tokio::test]
async fn a_malformed_operation_link_cannot_borrow_another_attempts_reply() {
    let f = Fixture::prepared().await;
    f.check(2).await;
    worker(&f.db, B, "desktop", P, "failed", Some(SECRET)).await;
    let op = id();
    sqlx::query("INSERT INTO worker_runs VALUES(?, ?, 4, 'dispatched', 1, NULL, NULL, ?)")
        .bind(&op)
        .bind(P)
        .bind(SECRET)
        .execute(&f.db)
        .await
        .unwrap();
    f.claim(&op, "replied").await;
    assert_eq!(
        f.post("messages", send(A, N, "another")).await,
        error(409, "stale_attempt")
    );
    assert_eq!(
        f.request("GET", &chat(), "", "").await,
        error(503, "store_unavailable")
    );
    assert_eq!(
        f.post("messages", cases()[2]["request_body"].clone()).await,
        error(503, "store_unavailable")
    );
}
