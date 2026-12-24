//! Acceptance tests at the Host binary boundary.
mod host_db_migration_fixture;

use std::{
    collections::BTreeMap, ffi::OsStr, net::SocketAddr, os::unix::ffi::OsStrExt, time::Duration,
};

use host_db_migration_fixture::Case;
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use serde_json::{Value, json};

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

async fn get(addr: SocketAddr, path: &str) -> Value {
    let response = client()
        .get(format!("http://{addr}{path}"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200, "GET {path}");
    let body = response.bytes().await.unwrap();
    assert!(body.len() <= 16 * 1024, "oversized response: {path}");
    serde_json::from_slice(&body).unwrap()
}

async fn put(addr: SocketAddr, path: &str, body: &Value) -> Value {
    let response = client()
        .put(format!("http://{addr}{path}"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200, "PUT {path}");
    let body = response.bytes().await.unwrap();
    assert!(body.len() <= 16 * 1024, "oversized response: {path}");
    serde_json::from_slice(&body).unwrap()
}

async fn schema(db: &mut SqliteConnection) -> BTreeMap<String, Option<String>> {
    sqlx::query_as("SELECT type || ':' || name, sql FROM sqlite_schema")
        .fetch_all(db)
        .await
        .unwrap()
        .into_iter()
        .collect()
}

#[tokio::test]
async fn fresh_host_records_the_reylo_baseline_once() {
    let case = Case::empty();
    for _ in 0..2 {
        let mut host = case.launch();
        let addr = host.ready().await;
        assert_eq!(get(addr, "/v1/projects").await, json!({"projects":[]}));
        host.stop().await;
        let journal: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&mut case.db().await)
            .await
            .unwrap();
        assert_eq!(journal, "wal");
        let migrations: i64 =
            sqlx::query_scalar("SELECT count(*) FROM __reylo_migrations WHERE name='init.sql'")
                .fetch_one(&mut case.db().await)
                .await
                .unwrap();
        assert_eq!(migrations, 1);
    }
}

#[tokio::test]
async fn final_report_migration_preserves_existing_subagent_history() {
    let case = Case::empty();
    let mut host = case.launch();
    host.ready().await;
    host.stop().await;

    let mut db = case.db().await;
    sqlx::raw_sql(
        "ALTER TABLE subagent_attempts DROP COLUMN final_report;
         DELETE FROM __reylo_migrations WHERE name LIKE '%_subagent_final_report.sql';
         INSERT INTO subagent_runs(id,parent_scope,parent_id,preset,arguments,title,task,reply,status,started_ms,ended_ms)
         VALUES('legacy-worker','plan','legacy-turn','explore','{}','Trace API','Trace API',
                'Saved findings','completed',1,2);",
    )
    .execute(&mut db)
    .await
    .unwrap();
    db.close().await.unwrap();

    let mut host = case.launch();
    host.ready().await;
    host.stop().await;

    let mut db = case.db().await;
    let reply: String =
        sqlx::query_scalar("SELECT reply FROM subagent_runs WHERE id='legacy-worker'")
            .fetch_one(&mut db)
            .await
            .unwrap();
    assert_eq!(reply, "Saved findings");
    let migrated: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('subagent_attempts') WHERE name='final_report')",
    )
    .fetch_one(&mut db)
    .await
    .unwrap();
    assert!(migrated);
}

#[tokio::test]
async fn managed_host_refuses_drift_before_provider_preflight() {
    let case = Case::empty();
    let mut host = case.launch();
    host.ready().await;
    host.stop().await;
    let mut db = case.db().await;
    sqlx::query("CREATE INDEX manually_added_project_index ON projects(name)")
        .execute(&mut db)
        .await
        .unwrap();
    let before = schema(&mut db).await;
    db.close().await.unwrap();
    case.launch()
        .expect_refusal("Could not run Host migrations")
        .await;
    assert_eq!(schema(&mut case.db().await).await, before);
}

#[tokio::test]
async fn host_refuses_pre_reylo_data_without_modifying_it() {
    let case = Case::empty();
    let mut db = case.db().await;
    sqlx::raw_sql(
        "PRAGMA user_version=15;
         CREATE TABLE projects(project_id TEXT PRIMARY KEY);
         INSERT INTO projects VALUES('saved-project');",
    )
    .execute(&mut db)
    .await
    .unwrap();
    db.close().await.unwrap();
    let original = case.database_bytes();
    case.launch()
        .expect_refusal("Host database predates Reylo. Start with a fresh Sakti data directory.")
        .await;
    assert_eq!(case.database_bytes(), original);
}

#[tokio::test]
async fn data_directory_with_uri_metacharacters_persists_across_restart() {
    let case = Case::with_data_name("data ?#%32");
    let request = json!({
        "request_id": uuid::Uuid::new_v4().to_string(),
        "expected_revision": 0,
        "default_selection": null,
        "pinned_agent_ids": [],
        "runtime_enablement": {"agent_id": "mistral-vibe", "enabled": false},
    });

    let mut host = case.launch();
    let addr = host.ready().await;
    assert_eq!(get(addr, "/v1/projects").await, json!({"projects":[]}));
    let saved = put(addr, "/v1/agent-preferences", &request).await;
    assert_eq!(saved["disabled_agent_ids"], json!(["mistral-vibe"]));
    host.stop().await;

    let bytes = case.database_bytes();
    assert!(
        bytes.starts_with(b"SQLite format 3\0"),
        "Host did not write the exact requested database file ({} bytes)",
        bytes.len()
    );

    let mut host = case.launch();
    let addr = host.ready().await;
    let reloaded = get(addr, "/v1/agent-preferences").await;
    assert_eq!(reloaded["disabled_agent_ids"], json!(["mistral-vibe"]));
    assert_eq!(reloaded["revision"], saved["revision"]);
    host.stop().await;
}

#[tokio::test]
async fn host_refuses_non_utf8_data_directory_without_changing_its_database() {
    let case = Case::with_data_name(OsStr::from_bytes(b"data \xff"));
    let original = case.database_bytes();
    case.launch()
        .expect_refusal("Host data directory must be valid UTF-8 for runtime sessions.")
        .await;
    assert_eq!(case.database_bytes(), original);
}
