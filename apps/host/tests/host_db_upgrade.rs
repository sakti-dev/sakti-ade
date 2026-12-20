//! Acceptance at the Cargo binary boundary; no production schema includes.
mod host_db_upgrade_fixtures;

use std::{collections::BTreeMap, net::SocketAddr, time::Duration};

use host_db_upgrade_fixtures::Case;
use rusqlite::{Connection, types::Value as Cell};
use serde_json::{Value, json};

const MISSION: &str = "00000004-1111-4111-8111-111111111111";
const ATTEMPT: &str = "00000009-1111-4111-8111-111111111111";

fn version(db: &Connection) -> u32 {
    db.pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap()
}

fn schema(db: &Connection) -> BTreeMap<String, Option<String>> {
    db.prepare("SELECT type || ':' || name, sql FROM sqlite_schema")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

// Compare complete rows, including operation bindings, the exact frozen JSON,
// permission receipts and transcript sequence numbers, not just counts.
type History = BTreeMap<&'static str, Vec<Vec<Cell>>>;

fn history(db: &Connection) -> History {
    let check = "SELECT count(*) FROM pragma_foreign_key_check";
    let broken: i64 = db.query_row(check, [], |r| r.get(0)).unwrap();
    assert_eq!(broken, 0, "dangling foreign keys");
    let mut records = History::new();
    for table in [
        "plan_turns",
        "mission_preparations",
        "mission_approvals",
        "mission_attempts",
        "specify_revisions",
        "specify_approvals",
        "mission_delivery_gate",
        "slice_generations",
        "lifecycle_worker_attempts",
        "lifecycle_current_workers",
        "worker_control",
        "worker_runs",
        "worker_chat_attempts",
        "worker_chat_messages",
        "worker_action_requests",
        "worker_action_receipts",
        "worker_recovery_notices",
    ] {
        if table == "worker_recovery_notices" && version(db) == 13 {
            records.insert(table, Vec::new());
            continue;
        }
        let sql = format!("SELECT * FROM {table} ORDER BY rowid");
        let mut query = db.prepare(&sql).unwrap();
        let columns = query.column_count();
        let rows = query
            .query_map([], |r| {
                (0..columns)
                    .map(|i| r.get(i))
                    .collect::<rusqlite::Result<Vec<Cell>>>()
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        records.insert(table, rows);
    }
    records
}

fn unchanged(db: &Connection, original: &History) {
    let current = history(db);
    for (table, rows) in original {
        assert!(current.get(table) == Some(rows), "changed history: {table}");
    }
}

async fn get(addr: SocketAddr, path: &str) -> Value {
    let response = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
        .get(format!("http://{addr}{path}"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200, "GET {path}");
    let body = response.bytes().await.unwrap();
    assert!(body.len() <= 16 * 1024, "oversized response: {path}");
    serde_json::from_slice(&body).unwrap()
}

async fn verify_boot(case: &Case, original: &History) {
    let mut host = case.launch();
    let addr = host.ready().await;
    let plan = get(addr, "/v1/plan").await;
    assert_eq!(plan["turns"].as_array().unwrap().len(), 1);
    assert_eq!(plan["turns"][0]["status"], "completed");
    assert_eq!(plan["turns"][0]["assistant_text"], "Check row counts.");

    let references = format!("/v1/missions/{MISSION}/specification/revisions/1/references");
    assert_eq!(get(addr, &references).await, json!({"references":[]}));
    let path = format!("/v1/missions/{MISSION}/work-slices/api/chat");
    let chat = get(addr, &path).await;
    assert_eq!(chat["attempt_id"], ATTEMPT);
    assert_eq!(chat["chat_state"], "closed");
    assert_eq!(chat["can_send"], false);
    assert_eq!(
        chat["messages"],
        json!([
            {"sequence":7,"attempt_id":ATTEMPT,"request_id":"00000014-1111-4111-8111-111111111111",
             "text":"Were rows lost?","status":"replied","reply_generation":4},
            {"sequence":8,"attempt_id":ATTEMPT,"request_id":"00000015-1111-4111-8111-111111111111",
             "text":"Recheck.","status":"failed","reply_generation":6}
        ])
    );
    // No context_origin: an old reply is not evidence of native resume.
    assert_eq!(
        chat["replies"],
        json!([
            {"generation":2,"message_sequence":null,"text":"Inspected.",
             "operation_id":"00000010-1111-4111-8111-111111111111","running":false,"error_code":null},
            {"generation":4,"message_sequence":7,"text":"No rows dropped.",
             "operation_id":"00000011-1111-4111-8111-111111111111","running":false,"error_code":null},
            {"generation":6,"message_sequence":8,"text":"Partial.",
             "operation_id":"00000012-1111-4111-8111-111111111111","running":false,"error_code":"protocol_error"}
        ])
    );
    host.stop().await;

    let db = case.db();
    assert_eq!(version(&db), 15);
    unchanged(&db, original);
    let objects = schema(&db);
    for key in [
        "table:worker_recovery_notices",
        "table:specify_revision_references",
        "table:plan_answer_selections",
        "table:agent_role_preferences",
        "table:verify_reviewer_bindings",
        "table:verify_chat_messages",
        "table:verify_chat_attempts",
        "index:verify_chat_history",
        "index:worker_native_run_key",
        "index:worker_native_owner",
        "trigger:worker_native_dispatch_guard",
        "trigger:worker_native_boundary_guard",
    ] {
        assert!(objects.contains_key(key), "missing {key}");
    }
    for table in [
        "worker_native_dispatches",
        "worker_native_boundaries",
        "worker_native_missing",
    ] {
        assert!(objects.contains_key(&format!("table:{table}")));
        let count: i64 = db
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0, "invented native history: {table}");
    }
}

#[tokio::test]
async fn populated_v14_survives_upgrade_and_clean_restart_without_replay() {
    let case = Case::v13();
    let db = case.db();
    db.execute_batch(include_str!("host_db_upgrade_fixtures/v14.sql"))
        .unwrap();
    assert_eq!(version(&db), 14);
    let original = history(&db);
    assert!(original.values().all(|rows| !rows.is_empty()));
    drop(db);

    verify_boot(&case, &original).await;
    verify_boot(&case, &original).await;
}

#[tokio::test]
async fn late_native_ddl_failure_rolls_back_recovery_schema_and_version() {
    let case = Case::v13();
    let db = case.db();
    assert_eq!(version(&db), 13);
    let original = history(&db);
    // This is not an unknown-version rejection. Host writes the v14 table and
    // user_version, then the v15 run key, dispatches and boundaries before
    // CREATE TABLE collides. Leave the earlier object names unobstructed.
    db.execute_batch(
        "CREATE TABLE worker_native_missing(sentinel TEXT);
         INSERT INTO worker_native_missing VALUES('keep');",
    )
    .unwrap();
    let before = schema(&db);
    assert!(!before.contains_key("table:worker_recovery_notices"));
    assert!(!before.contains_key("index:worker_native_run_key"));
    drop(db);

    case.launch().expect_migration_failure().await;

    let db = case.db();
    assert_eq!(version(&db), 13);
    let mut after = schema(&db);
    // Plan owns these tables in the earlier startup transaction.
    // A late Services failure still rolls back *all* of Services, not Plan.
    for table in [
        "plan_answer_selections",
        "plan_native_checkpoints",
        "plan_index_failures",
    ] {
        let key = format!("table:{table}");
        if !before.contains_key(&key) {
            assert!(after.remove(&key).is_some());
            assert!(
                after
                    .remove(&format!("index:sqlite_autoindex_{table}_1"))
                    .is_some()
            );
            let rows: u64 = db
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(rows, 0);
        }
    }
    for key in before.keys().chain(after.keys()) {
        assert!(
            before.get(key) == after.get(key),
            "partial Services DDL: {key}"
        );
    }
    unchanged(&db, &original);
    let sentinel = "SELECT sentinel FROM worker_native_missing";
    let value: String = db.query_row(sentinel, [], |r| r.get(0)).unwrap();
    assert_eq!(value, "keep");

    // Control: remove just the collision, then let the same binary upgrade
    // this same database. No fixture SQL performs either upgrade under test.
    db.execute_batch("DROP TABLE worker_native_missing")
        .unwrap();
    drop(db);
    verify_boot(&case, &original).await;
}

#[tokio::test]
async fn current_database_installs_references_and_preserves_snapshot_across_restart() {
    use sha2::{Digest, Sha256};
    let case = Case::v13();
    let original = history(&case.db());
    verify_boot(&case, &original).await;
    // Simulate a pre-feature, already-v15 database. No version bump or
    // reference backfill is needed to keep the historical approval readable.
    case.db()
        .execute_batch("DROP TABLE specify_revision_references")
        .unwrap();
    verify_boot(&case, &original).await;

    let text = "Cross-project evidence.\r\n";
    let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
    let mut reference = json!({
        "id":"shared","source":{"kind":"mission","name":"shared.md"},
        "purpose":"context","audience_project_ids":[],
        "version":{"kind":"snapshot","sha256":hash}
    });
    case.db()
        .execute(
            "INSERT INTO specify_revision_references
         (mission_id,revision,ordinal,reference_id,metadata_json,content,sha256)
         VALUES(?,1,0,'shared',?,?,?)",
            rusqlite::params![MISSION, reference.to_string(), text, hash],
        )
        .unwrap();
    reference["text"] = json!(text);
    let mut host = case.launch();
    let addr = host.ready().await;
    let path = format!("/v1/missions/{MISSION}/specification/revisions/1/references");
    assert_eq!(get(addr, &path).await, json!({"references":[reference]}));
    host.stop().await;
    let db = case.db();
    assert_eq!(version(&db), 15);
    unchanged(&db, &original);
    let stored: (String, String) = db
        .query_row(
            "SELECT content,sha256 FROM specify_revision_references",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(stored, (text.to_owned(), hash));
}

#[tokio::test]
async fn same_named_reference_columns_without_constraints_abort_services_upgrade() {
    let case = Case::v13();
    let db = case.db();
    let original = history(&db);
    db.execute_batch(
        "CREATE TABLE specify_revision_references(
           mission_id TEXT,revision INTEGER,ordinal INTEGER,reference_id TEXT,
           metadata_json TEXT,content TEXT,sha256 TEXT
         );",
    )
    .unwrap();
    let key = "table:specify_revision_references";
    let before = schema(&db)[key].clone();
    drop(db);
    case.launch().expect_migration_failure().await;
    let db = case.db();
    assert_eq!(version(&db), 13);
    assert_eq!(schema(&db)[key], before);
    assert!(!schema(&db).contains_key("table:worker_recovery_notices"));
    unchanged(&db, &original);
}

#[tokio::test]
async fn verify_chat_installs_on_current_database_and_rejects_a_collision_atomically() {
    let case = Case::v13();
    let original = history(&case.db());
    verify_boot(&case, &original).await;
    let db = case.db();
    db.execute_batch(
        "DROP TABLE verify_chat_attempts;
         DROP TABLE verify_chat_messages;
         CREATE TABLE verify_chat_attempts(sentinel TEXT);
         INSERT INTO verify_chat_attempts VALUES('keep');",
    )
    .unwrap();
    drop(db);
    case.launch().expect_migration_failure().await;
    let db = case.db();
    assert_eq!(version(&db), 15);
    assert!(!schema(&db).contains_key("table:verify_chat_messages"));
    let sentinel: String = db
        .query_row("SELECT sentinel FROM verify_chat_attempts", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(sentinel, "keep");
    unchanged(&db, &original);
    db.execute_batch("DROP TABLE verify_chat_attempts").unwrap();
    drop(db);
    verify_boot(&case, &original).await;
    verify_boot(&case, &original).await;
}

#[tokio::test]
async fn work_slice_takeovers_installs_on_current_database_and_rejects_a_collision_atomically() {
    let case = Case::v13();
    let original = history(&case.db());
    verify_boot(&case, &original).await;
    let db = case.db();
    assert!(schema(&db).contains_key("table:work_slice_takeovers"));
    db.execute_batch(
        "DROP TABLE work_slice_takeovers;
         CREATE TABLE work_slice_takeovers(sentinel TEXT);
         INSERT INTO work_slice_takeovers VALUES('keep');",
    )
    .unwrap();
    drop(db);
    case.launch().expect_migration_failure().await;
    let db = case.db();
    assert_eq!(version(&db), 15);
    let sentinel: String = db
        .query_row("SELECT sentinel FROM work_slice_takeovers", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(sentinel, "keep");
    unchanged(&db, &original);
    db.execute_batch("DROP TABLE work_slice_takeovers").unwrap();
    drop(db);
    verify_boot(&case, &original).await;
    assert!(schema(&case.db()).contains_key("table:work_slice_takeovers"));
}
