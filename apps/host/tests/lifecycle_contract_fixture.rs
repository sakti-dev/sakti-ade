//! Executable checks for the frozen Dot handoff fixture and boundary.
#[allow(
    dead_code,
    reason = "Fixture exercises only the published cross-task types"
)]
#[path = "../src/lifecycle_contract.rs"]
mod lifecycle_contract;

use lifecycle_contract::{
    CompletedAttempt, IntegrationReceipt, ReviewInput, ReviewVerdict, SliceDeclaration,
};
use rusqlite::{Connection, params};
use serde_json::Value;

#[test]
fn fixture_roundtrips_the_boundaries() {
    let cases: Value = serde_json::from_str(include_str!("lifecycle_fixtures/cases.json")).unwrap();
    let completion: CompletedAttempt = serde_json::from_value(cases["completed"].clone()).unwrap();
    let integrated: IntegrationReceipt =
        serde_json::from_value(cases["integrated"].clone()).unwrap();
    let review: ReviewInput = serde_json::from_value(cases["passed_review"].clone()).unwrap();
    let verdict: ReviewVerdict = serde_json::from_value(cases["pass"].clone()).unwrap();
    let findings: ReviewVerdict = serde_json::from_value(cases["fail"].clone()).unwrap();
    let rework: Vec<SliceDeclaration> = serde_json::from_value(cases["rework"].clone()).unwrap();
    assert_eq!(completion.key, integrated.key);
    assert_eq!(completion.result_commit, integrated.mission_commit);
    assert_eq!(review.projects[0].mission_commit, integrated.mission_commit);
    assert_ne!(
        review.projects[1].target_commit,
        cases["moved_unmerged_target"]
    );
    assert!(matches!(verdict, ReviewVerdict::Passed { .. }));
    assert!(matches!(findings, ReviewVerdict::Findings { .. }));
    assert_ne!(rework[0].id, completion.key.slice_id);
    assert_eq!(rework[0].depends_on, [completion.key.slice_id]);
}

#[test]
fn schema_links_immutable_attempt_and_integration_evidence() {
    let cases: Value = serde_json::from_str(include_str!("lifecycle_fixtures/cases.json")).unwrap();
    let completion: CompletedAttempt = serde_json::from_value(cases["completed"].clone()).unwrap();
    let receipt: IntegrationReceipt = serde_json::from_value(cases["integrated"].clone()).unwrap();
    let key = completion.key;
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         CREATE TABLE build_authorizations(build_id TEXT PRIMARY KEY);
         CREATE TABLE build_members(build_id TEXT, project_id TEXT, PRIMARY KEY(build_id,project_id));",
    )
    .unwrap();
    db.execute_batch(include_str!("../src/lifecycle_schema.sql"))
        .unwrap();
    db.execute(
        "INSERT INTO build_authorizations VALUES(?1)",
        [&key.build_id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO build_members VALUES(?1,?2)",
        params![key.build_id, key.project_id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO lifecycle_state(build_id,phase,round,version) VALUES(?1,'build',1,1)",
        [&key.build_id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO lifecycle_worker_attempts(
            attempt_id,build_id,slice_id,project_id,base_commit,branch,path,
            directory_id,state,version,permission_mode
        ) VALUES(?1,?2,?3,?4,?5,'worker-branch','/fixture/worker','42:73','completed',1,'full_access')",
        params![key.attempt_id, key.build_id, key.slice_id, key.project_id, completion.base_commit],
    ).unwrap();
    let publish = || {
        db.execute(
            "INSERT INTO lifecycle_integrations VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                key.build_id,
                key.slice_id,
                key.project_id,
                key.attempt_id,
                receipt.previous_mission_commit,
                receipt.mission_commit
            ],
        )
    };
    assert!(
        publish().is_err(),
        "a receipt requires a verified completion"
    );
    db.execute(
        "INSERT INTO lifecycle_completed_attempts VALUES(?1,?2)",
        params![key.attempt_id, completion.result_commit],
    )
    .unwrap();
    assert_eq!(publish().unwrap(), 1);
    assert!(
        publish().is_err(),
        "a slice can have only one winning receipt"
    );
}
