use lifecycle_contract::{
    CompletedAttempt, IntegrationReceipt, ReviewInput, ReviewVerdict, SliceDeclaration,
};
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use serde_json::Value;

#[test]
fn fixture_roundtrips_the_boundaries() {
    let cases: Value = serde_json::from_str(include_str!("fixtures/cases.json")).unwrap();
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

#[tokio::test]
async fn schema_links_immutable_attempt_and_integration_evidence() {
    let cases: Value = serde_json::from_str(include_str!("fixtures/cases.json")).unwrap();
    let completion: CompletedAttempt = serde_json::from_value(cases["completed"].clone()).unwrap();
    let receipt: IntegrationReceipt = serde_json::from_value(cases["integrated"].clone()).unwrap();
    let key = completion.key;
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql(
        "PRAGMA foreign_keys=ON;
         CREATE TABLE build_authorizations(build_id TEXT PRIMARY KEY);
         CREATE TABLE build_members(build_id TEXT, project_id TEXT, PRIMARY KEY(build_id,project_id));",
    )
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../../../tests/fixtures/schema/lifecycle.sql"))
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO build_authorizations VALUES(?1)")
        .bind(&key.build_id)
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO build_members VALUES(?1,?2)")
        .bind(&key.build_id)
        .bind(&key.project_id)
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lifecycle_state(build_id,phase,round,version) VALUES(?1,'build',1,1)")
        .bind(&key.build_id)
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO lifecycle_worker_attempts(
            attempt_id,build_id,slice_id,project_id,base_commit,branch,path,
            directory_id,state,version,permission_mode
        ) VALUES(?1,?2,?3,?4,?5,'worker-branch','/fixture/worker','42:73','completed',1,'full_access')",
    )
    .bind(&key.attempt_id)
    .bind(&key.build_id)
    .bind(&key.slice_id)
    .bind(&key.project_id)
    .bind(&completion.base_commit)
    .execute(&mut db)
    .await
    .unwrap();
    let publish_sql = "INSERT INTO lifecycle_integrations VALUES(?1,?2,?3,?4,?5,?6)";
    assert!(
        sqlx::query(publish_sql)
            .bind(&key.build_id)
            .bind(&key.slice_id)
            .bind(&key.project_id)
            .bind(&key.attempt_id)
            .bind(&receipt.previous_mission_commit)
            .bind(&receipt.mission_commit)
            .execute(&mut db)
            .await
            .is_err(),
        "a receipt requires a verified completion"
    );
    sqlx::query("INSERT INTO lifecycle_completed_attempts VALUES(?1,?2)")
        .bind(&key.attempt_id)
        .bind(&completion.result_commit)
        .execute(&mut db)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query(publish_sql)
            .bind(&key.build_id)
            .bind(&key.slice_id)
            .bind(&key.project_id)
            .bind(&key.attempt_id)
            .bind(&receipt.previous_mission_commit)
            .bind(&receipt.mission_commit)
            .execute(&mut db)
            .await
            .unwrap()
            .rows_affected(),
        1
    );
    assert!(
        sqlx::query(publish_sql)
            .bind(&key.build_id)
            .bind(&key.slice_id)
            .bind(&key.project_id)
            .bind(&key.attempt_id)
            .bind(&receipt.previous_mission_commit)
            .bind(&receipt.mission_commit)
            .execute(&mut db)
            .await
            .is_err(),
        "a slice can have only one winning receipt"
    );
}

#[test]
fn worker_replaces_the_whole_configuration_and_never_inherits_a_profile() {
    use lifecycle_contract::{resolve_worker, valid_worker};
    use serde_json::json;
    let leader = serde_json::from_value(json!({
        "configuration":{"agent_id":"mistral-vibe","model":"large","options":{"thinking":"high"}},
        "profile_id":"33333333-3333-4333-8333-333333333333"
    }))
    .unwrap();
    assert_eq!(resolve_worker(None, &leader), leader);
    for id in ["mistral-vibe", "pi", "codex", "antigravity"] {
        let declared =
            serde_json::from_value(json!({"agent_id":id,"model":null,"options":{}})).unwrap();
        assert!(valid_worker(&declared));
        let choice = resolve_worker(Some(&declared), &leader);
        assert_eq!(choice.configuration, declared);
        assert!(choice.profile_id.is_none());
    }
}
