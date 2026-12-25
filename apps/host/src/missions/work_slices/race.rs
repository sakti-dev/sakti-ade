//! Separate SQLite connections race on the same stale recommendation.
use super::{
    claims::{candidate_sqlx, claim_sqlx},
    store,
};
use reylo::sqlx::{
    self, Connection as _,
    sqlite::{SqliteConnectOptions, SqliteConnection},
};
use std::{collections::BTreeSet, fs, path::Path, sync::Arc, time::Duration};
use tokio::{sync::Barrier, task::JoinSet};
use uuid::Uuid;

async fn connect(path: &Path) -> SqliteConnection {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));
    SqliteConnection::connect_with(&options).await.unwrap()
}

async fn seed(db: &mut SqliteConnection, path: &Path, ids: &[&str]) -> String {
    let mid = Uuid::new_v4().to_string();
    let bid = Uuid::new_v4().to_string();
    let pid = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO mission_approvals(mission_id) VALUES(?)")
        .bind(&mid)
        .execute(&mut *db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO mission_members VALUES(?,?)")
        .bind(&mid)
        .bind(&pid)
        .execute(&mut *db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO mission_delivery_gate VALUES(?,1,1,?)")
        .bind(&mid)
        .bind(&bid)
        .execute(&mut *db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO build_authorizations(build_id,mission_id,revision,specification,state,error) VALUES(?,?,1,'{}','ready',NULL)")
        .bind(&bid)
        .bind(&mid)
        .execute(&mut *db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO build_members VALUES(?,?,'refs/heads/main',?,?,'{}','dir','/owned','ready',NULL)",
    )
    .bind(&bid)
    .bind(&pid)
    .bind("a".repeat(40))
    .bind(format!("sakti/m/{mid}/{pid}"))
    .execute(&mut *db)
    .await
    .unwrap();
    let intent = Arc::new(store::begin_sqlx(db).await.unwrap().unwrap());
    assert!(store::begin_sqlx(db).await.unwrap().is_none());
    let slices: Vec<_> = ids
        .iter()
        .map(|id| {
            serde_json::json!({
                "id":id, "project_id":pid,"title":"Title","objective":"Work","depends_on":[]
            })
        })
        .collect();
    let accepted = Arc::new(Ok(serde_json::json!({"slices":slices}).to_string()));
    let barrier = Arc::new(Barrier::new(2));
    let mut writers = JoinSet::new();
    for _ in 0..2 {
        let path = path.to_path_buf();
        let intent = intent.clone();
        let accepted = accepted.clone();
        let barrier = barrier.clone();
        writers.spawn(async move {
            let mut connection = connect(&path).await;
            barrier.wait().await;
            store::finish_sqlx(&mut connection, &intent, &accepted)
                .await
                .is_ok()
        });
    }
    let mut publications = 0;
    while let Some(res) = writers.join_next().await {
        if res.unwrap() {
            publications += 1;
        }
    }
    assert_eq!(publications, 1);
    mid
}

#[tokio::test]
async fn sequential_builder_reserves_the_existing_mission_worktree() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("claims.db");
    let mut db = connect(&path).await;
    sqlx::raw_sql(concat!(
        "CREATE TABLE mission_approvals(sequence INTEGER PRIMARY KEY,mission_id TEXT UNIQUE);
         CREATE TABLE mission_members(mission_id TEXT,project_id TEXT);
         CREATE TABLE orchestration_approvals(mission_id TEXT,revision INTEGER,mode TEXT);
         CREATE TABLE orchestration_handoffs(build_id TEXT,step_id TEXT);",
        include_str!("../../../tests/fixtures/schema/delivery-gate.sql"),
        include_str!("../../../tests/fixtures/schema/build.sql"),
        include_str!("../../../tests/fixtures/schema/work-slices.sql")
    ))
    .execute(&mut db)
    .await
    .unwrap();
    let mission = seed(&mut db, &path, &["builder"]).await;
    let project: String = sqlx::query_scalar("SELECT project_id FROM mission_members")
        .fetch_one(&mut db)
        .await
        .unwrap();
    let worktree = root
        .path()
        .join("missions")
        .join(&mission)
        .join("worktrees")
        .join(&project);
    sqlx::query("UPDATE build_members SET path=?")
        .bind(worktree.to_str())
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO orchestration_approvals SELECT mission_id,revision,'seq' FROM build_authorizations;
         INSERT INTO orchestration_handoffs SELECT build_id,'builder' FROM build_authorizations;",
    )
    .execute(&mut db).await.unwrap();

    let skip = BTreeSet::new();
    let candidate = candidate_sqlx(&mut db, &skip).await.unwrap().unwrap();
    let reservation = claim_sqlx(&mut db, root.path(), &candidate, &skip, &"a".repeat(40))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(Path::new(&reservation.attempt.path), worktree);
    assert_eq!(
        reservation.attempt.branch,
        format!("sakti/m/{mission}/{project}")
    );
    assert_eq!(reservation.attempt.directory_id.as_deref(), Some("dir"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn contention_reserves_once_and_rotates_only_on_committed_claims() {
    let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
    fs::create_dir(&root).unwrap();
    let path = root.join("claims.db");
    let mut db = connect(&path).await;
    sqlx::raw_sql(concat!(
        "CREATE TABLE mission_approvals(sequence INTEGER PRIMARY KEY,mission_id TEXT UNIQUE);
         CREATE TABLE mission_members(mission_id TEXT,project_id TEXT);",
        include_str!("../../../tests/fixtures/schema/delivery-gate.sql"),
        include_str!("../../../tests/fixtures/schema/build.sql"),
        include_str!("../../../tests/fixtures/schema/work-slices.sql")
    ))
    .execute(&mut db)
    .await
    .unwrap();
    let first = seed(&mut db, &path, &["a", "b", "c"]).await;
    let skip = BTreeSet::new();
    for expected in ["a", "b"] {
        let barrier = Arc::new(Barrier::new(4));
        let mut racers = JoinSet::new();
        for _ in 0..4 {
            let path = path.clone();
            let root = root.clone();
            let skip = skip.clone();
            let barrier = barrier.clone();
            racers.spawn(async move {
                let mut c = connect(&path).await;
                let job = candidate_sqlx(&mut c, &skip).await.unwrap().unwrap();
                barrier.wait().await;
                assert_eq!(job.slice, expected);
                claim_sqlx(&mut c, &root, &job, &skip, &"b".repeat(40))
                    .await
                    .unwrap()
            });
        }
        let mut winners = 0;
        while let Some(res) = racers.join_next().await {
            if res.unwrap().is_some() {
                winners += 1;
            }
        }
        assert_eq!(winners, 1);
    }
    let second = seed(&mut db, &path, &["a", "b", "c"]).await;
    assert!(candidate_sqlx(&mut db, &skip).await.unwrap().is_none());
    let cursor = async |c: &mut SqliteConnection| -> String {
        sqlx::query_scalar("SELECT last_mission FROM slice_cursor")
            .fetch_one(c)
            .await
            .unwrap()
    };
    assert_eq!(cursor(&mut db).await, first);
    sqlx::query(
        "UPDATE slice_attempts SET state='needs_attention',error_code='needs_attention'
                WHERE slice_id='a'",
    )
    .execute(&mut db)
    .await
    .unwrap();
    let next = candidate_sqlx(&mut db, &skip).await.unwrap().unwrap();
    assert_eq!(next.ledger.mission, second);
    assert_eq!(cursor(&mut db).await, first);
    sqlx::query("UPDATE build_members SET directory_id='changed' WHERE build_id=?")
        .bind(&next.ledger.build)
        .execute(&mut db)
        .await
        .unwrap();
    assert!(
        claim_sqlx(&mut db, &root, &next, &skip, &"a".repeat(40))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(cursor(&mut db).await, first);
    let fresh = candidate_sqlx(&mut db, &skip).await.unwrap().unwrap();
    assert!(
        claim_sqlx(&mut db, &root, &fresh, &skip, &"a".repeat(40))
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(cursor(&mut db).await, second);
    assert!(candidate_sqlx(&mut db, &skip).await.unwrap().is_none());
    drop(db);
    fs::remove_dir_all(root).unwrap();
}
