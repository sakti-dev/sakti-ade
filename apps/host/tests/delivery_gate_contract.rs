//! The shared delivery gate uses the same transaction as each domain write.
use reylo::sqlx::{self, Connection as _, SqliteConnection};

#[tokio::test]
async fn outdated_approval_cannot_authorize_build_and_authorized_build_blocks_edits() {
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql(concat!(
        "PRAGMA foreign_keys=ON; CREATE TABLE mission_approvals(mission_id TEXT PRIMARY KEY);
        INSERT INTO mission_approvals VALUES('mission');",
        include_str!("fixtures/schema/delivery-gate.sql"),
        "INSERT INTO mission_delivery_gate(mission_id,spec_revision,approved_revision)
         VALUES('mission',1,1);",
    ))
    .execute(&mut db)
    .await
    .unwrap();
    // A later draft preserves approval of revision 1, making it insufficient.
    sqlx::query("UPDATE mission_delivery_gate SET spec_revision=2 WHERE mission_id='mission' AND build_id IS NULL")
        .execute(&mut db).await.unwrap();
    for revision in [1, 2] {
        assert_eq!(authorize(&mut db, "build", revision).await, 0);
    }
    sqlx::query("UPDATE mission_delivery_gate SET approved_revision=2 WHERE mission_id='mission' AND build_id IS NULL")
        .execute(&mut db).await.unwrap();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    assert_eq!(authorize(&mut tx, "build", 2).await, 1);
    // A failed domain write must roll back the authorization in the same tx.
    tx.rollback().await.unwrap();
    assert_eq!(authorize(&mut db, "build", 2).await, 1);
    assert_eq!(
        sqlx::query("UPDATE mission_delivery_gate SET spec_revision=3 WHERE mission_id='mission' AND build_id IS NULL")
            .execute(&mut db).await.unwrap().rows_affected(),
        0
    );
    assert_eq!(authorize(&mut db, "other", 2).await, 0);
}

async fn authorize(db: &mut SqliteConnection, build: &str, revision: i64) -> u64 {
    sqlx::query("UPDATE mission_delivery_gate SET build_id=?1 WHERE mission_id='mission' AND spec_revision=?2 AND approved_revision=?2 AND build_id IS NULL")
        .bind(build)
        .bind(revision)
        .execute(db)
        .await
        .unwrap()
        .rows_affected()
}
