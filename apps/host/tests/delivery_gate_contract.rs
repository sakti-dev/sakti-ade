//! The shared delivery gate uses the same transaction as each domain write.
use rusqlite::{Connection, params};

#[test]
fn outdated_approval_cannot_authorize_build_and_authorized_build_blocks_edits() {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=ON; CREATE TABLE mission_approvals(mission_id TEXT PRIMARY KEY);
        INSERT INTO mission_approvals VALUES('mission');",
    )
    .unwrap();
    db.execute_batch(include_str!("../sql/migrations/005-delivery-gate.sql"))
        .unwrap();
    db.execute("INSERT INTO mission_delivery_gate(mission_id,spec_revision,approved_revision) VALUES(?1,1,1)", ["mission"]).unwrap();
    // A later draft preserves approval of revision 1, making it insufficient.
    db.execute("UPDATE mission_delivery_gate SET spec_revision=2 WHERE mission_id='mission' AND build_id IS NULL", []).unwrap();
    let authorize = "UPDATE mission_delivery_gate SET build_id=?1 WHERE mission_id=?2 AND spec_revision=?3 AND approved_revision=?3 AND build_id IS NULL";
    assert_eq!(
        db.execute(authorize, params!["build", "mission", 1])
            .unwrap(),
        0
    );
    assert_eq!(
        db.execute(authorize, params!["build", "mission", 2])
            .unwrap(),
        0
    );
    db.execute("UPDATE mission_delivery_gate SET approved_revision=2 WHERE mission_id='mission' AND build_id IS NULL", []).unwrap();
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    assert_eq!(
        tx.execute(authorize, params!["build", "mission", 2])
            .unwrap(),
        1
    );
    // A failed domain write must roll back the authorization in the same tx.
    tx.rollback().unwrap();
    assert_eq!(
        db.execute(authorize, params!["build", "mission", 2])
            .unwrap(),
        1
    );
    assert_eq!(db.execute("UPDATE mission_delivery_gate SET spec_revision=3 WHERE mission_id='mission' AND build_id IS NULL", []).unwrap(), 0);
    assert_eq!(
        db.execute(authorize, params!["other", "mission", 2])
            .unwrap(),
        0
    );
}
