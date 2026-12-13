//! Separate SQLite connections race on the same stale recommendation.
use super::{
    claims::{candidate, claim},
    store,
};
use rusqlite::{Connection, params};
use std::{collections::BTreeSet, fs, sync::Barrier, thread, time::Duration};
use uuid::Uuid;

fn connect(path: &std::path::Path) -> Connection {
    let db = Connection::open(path).unwrap();
    db.pragma_update(None, "foreign_keys", true).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db
}

fn seed(db: &mut Connection) -> String {
    let mid = Uuid::new_v4().to_string();
    let bid = Uuid::new_v4().to_string();
    let pid = Uuid::new_v4().to_string();
    db.execute(
        "INSERT INTO mission_approvals(mission_id) VALUES(?)",
        [&mid],
    )
    .unwrap();
    db.execute("INSERT INTO mission_members VALUES(?,?)", [&mid, &pid])
        .unwrap();
    db.execute(
        "INSERT INTO mission_delivery_gate VALUES(?,1,1,?)",
        [&mid, &bid],
    )
    .unwrap();
    db.execute(
        "INSERT INTO build_authorizations VALUES(?,?,1,'{}','ready',NULL)",
        [&bid, &mid],
    )
    .unwrap();
    db.execute(
        "INSERT INTO build_members VALUES(?,?,'refs/heads/main',?,?,'{}','dir','proj','/owned','ready',NULL)",
        params![bid, pid, "a".repeat(40), format!("sakti/m/{mid}/{pid}")],
    ).unwrap();
    let intent = store::begin(db).unwrap().unwrap();
    assert!(store::begin(db).unwrap().is_none());
    let slices = ["a", "b", "c"].map(|id| {
        serde_json::json!({
            "id":id, "project_id":pid,"title":"Title","objective":"Work","depends_on":[]
        })
    });
    let accepted = Ok(serde_json::json!({"slices":slices}).to_string());
    let path = std::path::PathBuf::from(db.path().unwrap());
    let barrier = Barrier::new(2);
    let publications = thread::scope(|scope| {
        let writers: Vec<_> = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    let mut connection = connect(&path);
                    barrier.wait();
                    store::finish(&mut connection, &intent, &accepted).is_ok()
                })
            })
            .collect();
        writers
            .into_iter()
            .filter_map(|writer| writer.join().unwrap().then_some(()))
            .count()
    });
    assert_eq!(publications, 1);
    mid
}

#[test]
fn contention_reserves_once_and_rotates_only_on_committed_claims() {
    let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
    fs::create_dir(&root).unwrap();
    let path = root.join("claims.db");
    let mut db = connect(&path);
    db.execute_batch(concat!(
        "CREATE TABLE mission_approvals(sequence INTEGER PRIMARY KEY,mission_id TEXT UNIQUE);
         CREATE TABLE mission_members(mission_id TEXT,project_id TEXT);",
        include_str!("../../../sql/migrations/005-delivery-gate.sql"),
        include_str!("../../../sql/migrations/007-build.sql"),
        include_str!("../../../sql/migrations/008-work-slices.sql")
    ))
    .unwrap();
    let first = seed(&mut db);
    let skip = BTreeSet::new();
    for expected in ["a", "b"] {
        let barrier = Barrier::new(4);
        let winners = thread::scope(|s| {
            let racers: Vec<_> = (0..4)
                .map(|_| {
                    s.spawn(|| {
                        let mut c = connect(&path);
                        let job = candidate(&c, &skip).unwrap().unwrap();
                        barrier.wait();
                        assert_eq!(job.slice, expected);
                        claim(&mut c, &root, &job, &skip, &"b".repeat(40)).unwrap()
                    })
                })
                .collect();
            racers.into_iter().filter_map(|r| r.join().unwrap()).count()
        });
        assert_eq!(winners, 1);
    }
    let second = seed(&mut db);
    assert!(candidate(&db, &skip).unwrap().is_none());
    let cursor = |c: &Connection| {
        c.query_row("SELECT last_mission FROM slice_cursor", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap()
    };
    assert_eq!(cursor(&db), first);
    db.execute(
        "UPDATE slice_attempts SET state='needs_attention',error_code='needs_attention'
                WHERE slice_id='a'",
        [],
    )
    .unwrap();
    let next = candidate(&db, &skip).unwrap().unwrap();
    assert_eq!(next.ledger.mission, second);
    assert_eq!(cursor(&db), first);
    db.execute(
        "UPDATE build_members SET directory_id='changed' WHERE build_id=?",
        [&next.ledger.build],
    )
    .unwrap();
    assert!(
        claim(&mut db, &root, &next, &skip, &"a".repeat(40))
            .unwrap()
            .is_none()
    );
    assert_eq!(cursor(&db), first);
    let fresh = candidate(&db, &skip).unwrap().unwrap();
    assert!(
        claim(&mut db, &root, &fresh, &skip, &"a".repeat(40))
            .unwrap()
            .is_some()
    );
    assert_eq!(cursor(&db), second);
    assert!(candidate(&db, &skip).unwrap().is_none());
    drop(db);
    fs::remove_dir_all(root).unwrap();
}
