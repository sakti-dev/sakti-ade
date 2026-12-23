//! Acceptance tests at the Host binary boundary.
mod host_db_migration_fixture;

use std::{collections::BTreeMap, net::SocketAddr, time::Duration};

use host_db_migration_fixture::Case;
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use serde_json::{Value, json};

async fn schema(db: &mut SqliteConnection) -> BTreeMap<String, Option<String>> {
    sqlx::query_as("SELECT type || ':' || name, sql FROM sqlite_schema")
        .fetch_all(db)
        .await
        .unwrap()
        .into_iter()
        .collect()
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

#[tokio::test]
async fn fresh_host_records_the_reylo_baseline_once() {
    let case = Case::empty();
    for _ in 0..2 {
        let mut host = case.launch();
        let addr = host.ready().await;
        assert_eq!(get(addr, "/v1/projects").await, json!({"projects":[]}));
        host.stop().await;
        let migrations: i64 =
            sqlx::query_scalar("SELECT count(*) FROM __reylo_migrations WHERE name='init.sql'")
                .fetch_one(&mut case.db().await)
                .await
                .unwrap();
        assert_eq!(migrations, 1);
    }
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
