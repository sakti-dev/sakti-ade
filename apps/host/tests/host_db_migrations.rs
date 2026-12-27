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
    case.before_subagent_final_report().await;

    let mut db = case.db().await;
    sqlx::raw_sql(
        "INSERT INTO subagent_runs(id,parent_scope,parent_id,preset,arguments,title,task,reply,status,started_ms,ended_ms)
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

const PLAN_WRITER_MIGRATION: &str = "20261225151421_blood_plan_writes.sql";

/// The pre-migration `inherit_worker_permission_mode`. Blood 0.0.23's
/// `bsqlite.Database.open_rw` reports `Error.Corrupt` for the UPSERT inside a
/// trigger body even though SQLite's integrity check passes.
const UPSERT_TRIGGER: &str = "
CREATE TRIGGER inherit_worker_permission_mode
AFTER INSERT ON lifecycle_state
BEGIN
    INSERT INTO worker_modes(build_id, mode)
    SELECT NEW.build_id, p.mode
    FROM build_authorizations AS b
    JOIN mission_permission_modes AS p USING(mission_id)
    WHERE b.build_id = NEW.build_id
    ON CONFLICT(build_id) DO NOTHING;
END;";

fn guarded_trigger(sql: Option<String>) -> String {
    let sql = sql.expect("inherit_worker_permission_mode trigger");
    assert!(!sql.contains("ON CONFLICT"), "{sql}");
    assert!(
        sql.contains("WHEN NOT EXISTS (SELECT 1 FROM worker_modes WHERE build_id = NEW.build_id)"),
        "{sql}"
    );
    sql
}

async fn trigger_sql(db: &mut SqliteConnection) -> Option<String> {
    sqlx::query_scalar(
        "SELECT sql FROM sqlite_schema
         WHERE type='trigger' AND name='inherit_worker_permission_mode'",
    )
    .fetch_optional(db)
    .await
    .unwrap()
}

async fn plan_table_ddl(db: &mut SqliteConnection, name: &str) -> String {
    let ddl: Option<String> =
        sqlx::query_scalar("SELECT sql FROM sqlite_schema WHERE type='table' AND name=?")
            .bind(name)
            .fetch_optional(db)
            .await
            .unwrap();
    ddl.unwrap_or_else(|| panic!("missing table {name}"))
}

/// Undo the newest Blood Build release in a disposable database.
///
/// An upgrade test rebuilds an older release's schema, which cannot carry a
/// migration applied after it: reylo refuses a history that is not a prefix of
/// the lock. A later wave extends this rollback with the tables its migration
/// adds.
async fn roll_back_the_build_slice_release(db: &mut SqliteConnection) {
    sqlx::raw_sql(
        "DELETE FROM __reylo_migrations WHERE name='20261227195250_single_verify_receipt.sql';
         DROP TABLE blood_codemode_approval_tickets;
         DROP TABLE blood_codemode_approval_leases;
         DELETE FROM __reylo_migrations WHERE name='20261226201849_blood_codemode_approvals.sql';
         DROP TABLE blood_integration_retries;
         DELETE FROM __reylo_migrations WHERE name='20261226191702_blood_integration_retries.sql';
         DROP TABLE blood_lifecycle_handoffs;
         DELETE FROM __reylo_migrations WHERE name='20261226175727_blood_lifecycle_handoffs.sql';
         DROP TABLE blood_project_workflow_items;
         DROP TABLE blood_project_workflow_approvals;
         DELETE FROM __reylo_migrations WHERE name='20261226154659_blood_project_workflow.sql';
         DROP TABLE blood_skill_install_requests;
         DROP TABLE blood_skill_origins;
         DROP TABLE blood_skill_files;
         DELETE FROM __reylo_migrations WHERE name='20261226134326_blood_skill_install.sql';
         DROP TABLE blood_skill_delivery_receipts;
         DROP TABLE blood_skill_delivery_items;
         DROP TABLE blood_skill_deliveries;
         DROP TABLE blood_skill_operations;
         DROP TABLE blood_skill_versions;
         DROP TABLE blood_skill_registry;
         DELETE FROM __reylo_migrations WHERE name='20261226130654_blood_managed_toolkits.sql';
         DROP TABLE blood_script_run_leases;
         DROP TABLE blood_script_runs;
         DELETE FROM __reylo_migrations WHERE name='20261226124028_blood_script_runs.sql';
         DROP TABLE blood_plan_cancellations;
         DELETE FROM __reylo_migrations WHERE name='20261226120004_blood_plan_cancellations.sql';
         DROP TABLE blood_build_agent_selections;
         DELETE FROM __reylo_migrations WHERE name='20261226120003_blood_agent_selections.sql';
         DROP TABLE blood_lifecycle_resume_items;
         DROP TABLE blood_lifecycle_resumes;
         DROP TABLE blood_multi_slice_retirements;
         DROP TABLE blood_multi_adjustments;
         DELETE FROM __reylo_migrations WHERE name='20261226120002_blood_mission_lifecycle.sql';
         DROP TABLE blood_worker_permission_answers;
         DROP TABLE blood_worker_permissions;
         DROP TABLE blood_multi_worker_commands;
         DROP TABLE blood_multi_worker_control;
         DROP TABLE blood_multi_repair_commands;
         DROP TABLE blood_multi_permission_modes;
         DELETE FROM __reylo_migrations WHERE name='20261226120001_blood_worker_recovery_permissions.sql';
         DROP TABLE blood_multi_reviews;
         DROP TABLE blood_multi_merge_receipts;
         DROP TABLE blood_multi_merge_operations;
         DROP TABLE blood_multi_integrations;
         DROP TABLE blood_multi_attempts;
         DROP TABLE blood_multi_slices;
         DROP TABLE blood_multi_pins;
         DROP TABLE blood_multi_builds;
         DELETE FROM __reylo_migrations WHERE name='20261226120000_blood_multi_delivery.sql';
         DELETE FROM __reylo_migrations WHERE name='20261226110000_blood_combined_merge.sql';
         DROP TABLE blood_merge_operations;
         DELETE FROM __reylo_migrations WHERE name='20261226103000_blood_merge.sql';
         DROP TABLE blood_delivery_results;
         DELETE FROM __reylo_migrations WHERE name='20261226101500_blood_integrate_verify.sql';",
    )
    .execute(&mut *db)
    .await
    .unwrap();
    sqlx::raw_sql(
        "DROP TABLE work_slice_attempts;
         DROP TABLE work_slices;
         DROP TABLE build_admissions;",
    )
    .execute(&mut *db)
    .await
    .unwrap();
    sqlx::query("DELETE FROM __reylo_migrations WHERE name=?")
        .bind(BUILD_SLICE_MIGRATION)
        .execute(db)
        .await
        .unwrap();
}

/// Undo the Blood Onboarding release in a disposable database, so an older
/// upgrade test starts from a history that is a prefix of the lock.
async fn roll_back_the_onboarding_storage_release(db: &mut SqliteConnection) {
    sqlx::raw_sql("DROP TABLE blood_onboarding_managed; DROP TABLE blood_onboarding;")
        .execute(&mut *db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM __reylo_migrations WHERE name=?")
        .bind(ONBOARDING_STORAGE_MIGRATION)
        .execute(db)
        .await
        .unwrap();
}

#[tokio::test]
async fn fresh_host_migrates_the_plan_writer_schema() {
    let case = Case::empty();
    let mut host = case.launch();
    host.ready().await;
    host.stop().await;

    let mut db = case.db().await;
    guarded_trigger(trigger_sql(&mut db).await).to_string();
    for name in ["plan_turn_selections", "plan_turn_projects"] {
        assert!(
            plan_table_ddl(&mut db, name).await.ends_with(") STRICT"),
            "{name} keeps the STRICT table it was declared with"
        );
    }
    let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM __reylo_migrations WHERE name=?")
        .bind(PLAN_WRITER_MIGRATION)
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(applied, 1);
    assert!(
        sqlx::query_scalar::<_, String>("PRAGMA integrity_check")
            .fetch_one(&mut db)
            .await
            .unwrap()
            .eq_ignore_ascii_case("ok")
    );
}

#[tokio::test]
async fn plan_writer_migration_upgrades_a_pre_migration_database() {
    let case = Case::empty();
    let mut host = case.launch();
    host.ready().await;
    host.stop().await;

    // Rebuild the released schema: the UPSERT trigger, no Blood Plan tables,
    // and no record of the migration that replaces them.
    let mut db = case.db().await;
    sqlx::raw_sql(
        "DROP TABLE plan_turn_selections;
         DROP TABLE plan_turn_projects;
         DROP TRIGGER inherit_worker_permission_mode;",
    )
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::raw_sql(UPSERT_TRIGGER)
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM __reylo_migrations WHERE name=?")
        .bind(PLAN_WRITER_MIGRATION)
        .execute(&mut db)
        .await
        .unwrap();
    roll_back_the_build_slice_release(&mut db).await;
    roll_back_the_onboarding_storage_release(&mut db).await;
    let before = schema(&mut db).await;
    let trigger = before["trigger:inherit_worker_permission_mode"]
        .as_deref()
        .expect("pre-migration trigger");
    assert!(
        trigger.contains("ON CONFLICT(build_id) DO NOTHING"),
        "{trigger}"
    );
    assert!(!before.contains_key("table:plan_turn_selections"));
    db.close().await.unwrap();

    let mut host = case.launch();
    host.ready().await;
    host.stop().await;

    let mut db = case.db().await;
    guarded_trigger(trigger_sql(&mut db).await).to_string();
    for name in ["plan_turn_selections", "plan_turn_projects"] {
        plan_table_ddl(&mut db, name).await;
        assert!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM __reylo_migrations WHERE name=?",)
                .bind(PLAN_WRITER_MIGRATION)
                .fetch_one(&mut db)
                .await
                .unwrap()
                == 1
        );
    }
    let upgraded = schema(&mut db).await;
    db.close().await.unwrap();

    // Repeated startup leaves data and schema stable.
    let mut host = case.launch();
    host.ready().await;
    host.stop().await;
    assert_eq!(schema(&mut case.db().await).await, upgraded);
}

const ONBOARDING_STORAGE_MIGRATION: &str = "20261225163216_blood_onboarding_storage.sql";

/// The Rust Onboarding document a released Host leaves for one Project.
const RUST_ONBOARDING_DOCUMENT: &str = r#"{"permission_mode":"full_access","state":"ready","attempt":"legacy-attempt","history":[],"workflow":[[{"id":"grilling","name":"grilling"}],[],[],[]]}"#;

async fn table_ddl(db: &mut SqliteConnection, name: &str) -> String {
    let ddl: Option<String> =
        sqlx::query_scalar("SELECT sql FROM sqlite_schema WHERE type='table' AND name=?")
            .bind(name)
            .fetch_optional(db)
            .await
            .unwrap();
    ddl.unwrap_or_else(|| panic!("missing table {name}"))
}

async fn onboarding_migration_applied(db: &mut SqliteConnection) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM __reylo_migrations WHERE name=?")
        .bind(ONBOARDING_STORAGE_MIGRATION)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn assert_integrity(db: &mut SqliteConnection) {
    assert!(
        sqlx::query_scalar::<_, String>("PRAGMA integrity_check")
            .fetch_one(db)
            .await
            .unwrap()
            .eq_ignore_ascii_case("ok")
    );
}

#[tokio::test]
async fn fresh_host_migrates_the_onboarding_storage_schema() {
    let case = Case::empty();
    let mut host = case.launch();
    host.ready().await;
    host.stop().await;

    let mut db = case.db().await;
    for name in ["blood_onboarding", "blood_onboarding_managed"] {
        assert!(
            table_ddl(&mut db, name).await.ends_with(") STRICT"),
            "{name} keeps the STRICT table it was declared with"
        );
    }
    assert_eq!(onboarding_migration_applied(&mut db).await, 1);
    assert_integrity(&mut db).await;
}

#[tokio::test]
async fn onboarding_storage_migration_preserves_rust_onboarding_data() {
    let case = Case::empty();
    let mut host = case.launch();
    host.ready().await;
    host.stop().await;

    // The released Host records the Mission identity, the Rust Onboarding
    // document, and the permission mode a user chose.
    let mut db = case.db().await;
    sqlx::raw_sql(
        "INSERT INTO projects(project_id,name,root_path,common_dir)
         VALUES('project-onboarding','Setup','/tmp/setup','/tmp/setup/.git');
         INSERT INTO onboarding_missions(mission_id,project_id)
         VALUES('mission-onboarding','project-onboarding');",
    )
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO project_onboarding(project_id,document) VALUES(?,?)")
        .bind("project-onboarding")
        .bind(RUST_ONBOARDING_DOCUMENT)
        .execute(&mut db)
        .await
        .unwrap();

    // Rebuild the schema the previous release tracked: no Blood Onboarding
    // tables and no record of the migration that adds them.
    roll_back_the_build_slice_release(&mut db).await;
    roll_back_the_onboarding_storage_release(&mut db).await;
    let before = schema(&mut db).await;
    assert!(!before.contains_key("table:blood_onboarding"));
    assert!(!before.contains_key("table:blood_onboarding_managed"));
    db.close().await.unwrap();

    let mut host = case.launch();
    host.ready().await;
    host.stop().await;

    let mut db = case.db().await;
    for name in ["blood_onboarding", "blood_onboarding_managed"] {
        table_ddl(&mut db, name).await;
        assert_eq!(onboarding_migration_applied(&mut db).await, 1);
    }
    // The Rust Mission, its document, and its permission mode survive untouched.
    let document: String = sqlx::query_scalar(
        "SELECT document FROM project_onboarding WHERE project_id='project-onboarding'",
    )
    .fetch_one(&mut db)
    .await
    .unwrap();
    assert_eq!(document, RUST_ONBOARDING_DOCUMENT);
    let mode: String = sqlx::query_scalar(
        "SELECT json_extract(document,'$.permission_mode')
         FROM project_onboarding WHERE project_id='project-onboarding'",
    )
    .fetch_one(&mut db)
    .await
    .unwrap();
    assert_eq!(mode, "full_access");
    let missions: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM onboarding_missions WHERE project_id='project-onboarding'",
    )
    .fetch_one(&mut db)
    .await
    .unwrap();
    assert_eq!(missions, 1);
    assert_integrity(&mut db).await;
    let upgraded = schema(&mut db).await;
    db.close().await.unwrap();

    // Repeated startup leaves data and schema stable.
    let mut host = case.launch();
    host.ready().await;
    host.stop().await;
    assert_eq!(schema(&mut case.db().await).await, upgraded);
}

const BUILD_SLICE_MIGRATION: &str = "20261225193425_blood_build_slices.sql";

async fn build_slice_migration_applied(db: &mut SqliteConnection) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM __reylo_migrations WHERE name=?")
        .bind(BUILD_SLICE_MIGRATION)
        .fetch_one(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn fresh_host_migrates_the_build_slice_schema() {
    let case = Case::empty();
    let mut host = case.launch();
    host.ready().await;
    host.stop().await;

    let mut db = case.db().await;
    for name in ["build_admissions", "work_slices", "work_slice_attempts"] {
        table_ddl(&mut db, name).await;
    }
    let index: Option<String> = sqlx::query_scalar(
        "SELECT sql FROM sqlite_schema
         WHERE type='index' AND name='work_slice_attempts_by_build'",
    )
    .fetch_optional(&mut db)
    .await
    .unwrap();
    assert!(
        index
            .as_ref()
            .is_some_and(|sql| sql.contains("work_slice_attempts(build_id)")),
        "{index:?}"
    );
    assert_eq!(build_slice_migration_applied(&mut db).await, 1);
    assert_integrity(&mut db).await;
}

#[tokio::test]
async fn build_slice_migration_preserves_build_rows_and_keys() {
    let case = Case::empty();
    let mut host = case.launch();
    host.ready().await;
    host.stop().await;

    // The released Host records a Build with its gate, its operation, and one
    // journaled event. None of the Blood Build tables exist yet.
    let mut db = case.db().await;
    sqlx::raw_sql(
        "PRAGMA foreign_keys=ON;
         INSERT INTO mission_proposals(proposal_id,origin_id,current_revision)
         VALUES('proposal-build','origin-build',1);
         INSERT INTO mission_revisions(proposal_id,revision,draft_json,evidence_json)
         VALUES('proposal-build',1,'{}','{}');
         INSERT INTO mission_approvals(mission_id,proposal_id,revision,conversation_id,
             brief_json,selection_json)
         VALUES('mission-build','proposal-build',1,'conversation-build','{}','{}');
         INSERT INTO mission_delivery_gate(mission_id,spec_revision,approved_revision)
         VALUES('mission-build',1,1);
         INSERT INTO build_authorizations(build_id,mission_id,revision,specification,state,error)
         VALUES('build-slice','mission-build',1,'spec','failed','harness_failed');
         INSERT INTO build_operations(request_id,build_id,kind,payload)
         VALUES('request-build','build-slice','approve','{}');
         INSERT INTO chat_stream_events(scope,conversation,turn,seq,last_seq,envelope)
         VALUES('worker','build-slice','attempt-old',1,1,'{}');",
    )
    .execute(&mut db)
    .await
    .unwrap();
    roll_back_the_build_slice_release(&mut db).await;
    let before = schema(&mut db).await;
    for name in ["build_admissions", "work_slices", "work_slice_attempts"] {
        assert!(!before.contains_key(&format!("table:{name}")));
    }
    db.close().await.unwrap();

    let mut host = case.launch();
    host.ready().await;
    host.stop().await;

    let mut db = case.db().await;
    sqlx::raw_sql("PRAGMA foreign_keys=ON;")
        .execute(&mut db)
        .await
        .unwrap();
    for name in ["build_admissions", "work_slices", "work_slice_attempts"] {
        table_ddl(&mut db, name).await;
    }
    assert_eq!(build_slice_migration_applied(&mut db).await, 1);

    // The Build, its gate, its operation, and its journaled event survive.
    let build: Option<String> =
        sqlx::query_scalar("SELECT state FROM build_authorizations WHERE build_id='build-slice'")
            .fetch_optional(&mut db)
            .await
            .unwrap();
    assert_eq!(build.as_deref(), Some("failed"));
    let gate: Option<i64> = sqlx::query_scalar(
        "SELECT approved_revision FROM mission_delivery_gate WHERE mission_id='mission-build'",
    )
    .fetch_optional(&mut db)
    .await
    .unwrap();
    assert_eq!(gate, Some(1));
    let operation: i64 =
        sqlx::query_scalar("SELECT count(*) FROM build_operations WHERE build_id='build-slice'")
            .fetch_one(&mut db)
            .await
            .unwrap();
    assert_eq!(operation, 1);
    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM chat_stream_events WHERE conversation='build-slice'",
    )
    .fetch_one(&mut db)
    .await
    .unwrap();
    assert_eq!(events, 1);

    // A terminal Work Slice keeps its attempt, and every new reference is
    // enforced: an orphan attempt cannot land and a referenced Build cannot go.
    sqlx::raw_sql(
        "INSERT INTO work_slices(build_id,slice_id,project_id,state,attempt_id,
             diff_paths,diff_patch,created_ms,updated_ms)
         VALUES('build-slice','slice-1','project-1','awaiting_integration','attempt-1',
             'src/lib.rs','diff',1,2);
         INSERT INTO work_slice_attempts(attempt_id,build_id,slice_id,state,started_ms,ended_ms)
         VALUES('attempt-1','build-slice','slice-1','finished',1,2);",
    )
    .execute(&mut db)
    .await
    .unwrap();
    assert!(
        sqlx::query(
            "INSERT INTO work_slice_attempts(attempt_id,build_id,slice_id,state,started_ms)
             VALUES('attempt-orphan','build-unknown','slice-1','active',1)"
        )
        .execute(&mut db)
        .await
        .is_err(),
        "an attempt must reference a stored Work Slice"
    );
    assert!(
        sqlx::query(
            "INSERT INTO work_slices(build_id,slice_id,project_id,state,created_ms,updated_ms)
             VALUES('build-unknown','slice-2','project-1','queued',1,2)"
        )
        .execute(&mut db)
        .await
        .is_err(),
        "a Work Slice must reference a stored Build"
    );
    assert!(
        sqlx::query("DELETE FROM build_authorizations WHERE build_id='build-slice'")
            .execute(&mut db)
            .await
            .is_err(),
        "a referenced Build cannot be deleted"
    );
    let terminal: Option<String> =
        sqlx::query_scalar("SELECT attempt_id FROM work_slices WHERE build_id='build-slice'")
            .fetch_optional(&mut db)
            .await
            .unwrap();
    assert_eq!(terminal.as_deref(), Some("attempt-1"));
    assert_integrity(&mut db).await;
    let upgraded = schema(&mut db).await;
    db.close().await.unwrap();

    // A fresh deploy reaches exactly the schema the upgraded database has.
    let fresh = Case::empty();
    let mut fresh_host = fresh.launch();
    fresh_host.ready().await;
    fresh_host.stop().await;
    assert_eq!(schema(&mut fresh.db().await).await, upgraded);

    // Repeated startup leaves data and schema stable.
    let mut host = case.launch();
    host.ready().await;
    host.stop().await;
    assert_eq!(schema(&mut case.db().await).await, upgraded);
}

#[tokio::test]
async fn migrated_lifecycle_insert_inherits_the_mission_permission_mode() {
    let case = Case::empty();
    let mut host = case.launch();
    host.ready().await;
    host.stop().await;

    let mut db = case.db().await;
    sqlx::raw_sql(
        "INSERT INTO mission_proposals(proposal_id,origin_id,current_revision)
         VALUES('proposal-inherit','origin-inherit',1);
         INSERT INTO mission_revisions(proposal_id,revision,draft_json,evidence_json)
         VALUES('proposal-inherit',1,'{}','{}');
         INSERT INTO mission_approvals(mission_id,proposal_id,revision,conversation_id,
             brief_json,selection_json)
         VALUES('mission-inherit','proposal-inherit',1,'conversation-inherit','{}','{}');
         INSERT INTO mission_delivery_gate(mission_id,spec_revision)
         VALUES('mission-inherit',1);
         INSERT INTO build_authorizations(build_id,mission_id,revision,specification,state)
         VALUES('build-inherit','mission-inherit',1,'spec','ready');
         INSERT INTO mission_permission_modes(mission_id,mode)
         VALUES('mission-inherit','accept_edits');
         INSERT INTO lifecycle_state(build_id,phase,round,version)
         VALUES('build-inherit','build',1,1);",
    )
    .execute(&mut db)
    .await
    .unwrap();

    let mode: Option<String> =
        sqlx::query_scalar("SELECT mode FROM worker_modes WHERE build_id='build-inherit'")
            .fetch_optional(&mut db)
            .await
            .unwrap();
    assert_eq!(mode.as_deref(), Some("accept_edits"));
}

#[tokio::test]
async fn migrated_worker_mode_trigger_preserves_and_rolls_back() {
    let case = Case::empty();
    let mut host = case.launch();
    host.ready().await;
    host.stop().await;

    // The deployed trigger text, over a reduced schema whose destination mode
    // CHECK can fail: the real `worker_modes` admits every mode the mission
    // table admits, so only a tightened fixture reaches that branch.
    let trigger = guarded_trigger(trigger_sql(&mut case.db().await).await);
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql(
        "PRAGMA foreign_keys=ON;
         CREATE TABLE mission_permission_modes(mission_id TEXT PRIMARY KEY, mode TEXT NOT NULL);
         CREATE TABLE build_authorizations(build_id TEXT PRIMARY KEY,
             mission_id TEXT NOT NULL REFERENCES mission_permission_modes(mission_id));
         CREATE TABLE worker_modes(build_id TEXT PRIMARY KEY, mode TEXT NOT NULL
             CHECK(mode IN ('ask_for_approval','accept_edits','full_access')));
         CREATE TABLE lifecycle_state(build_id TEXT PRIMARY KEY);",
    )
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(trigger.as_str()))
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO mission_permission_modes(mission_id,mode)
         VALUES('mission-new','accept_edits'),('mission-kept','full_access'),
               ('mission-bad','bogus_mode');
         INSERT INTO build_authorizations(build_id,mission_id)
         VALUES('build-new','mission-new'),('build-kept','mission-kept'),
               ('build-bad','mission-bad');
         INSERT INTO worker_modes(build_id,mode) VALUES('build-kept','ask_for_approval');",
    )
    .execute(&mut db)
    .await
    .unwrap();

    sqlx::query("INSERT INTO lifecycle_state(build_id) VALUES('build-new')")
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lifecycle_state(build_id) VALUES('build-kept')")
        .execute(&mut db)
        .await
        .unwrap();
    assert!(
        sqlx::query("INSERT INTO lifecycle_state(build_id) VALUES('build-bad')")
            .execute(&mut db)
            .await
            .is_err(),
        "a mode the destination rejects must roll the lifecycle insert back"
    );

    let modes: Vec<(String, String)> =
        sqlx::query_as("SELECT build_id, mode FROM worker_modes ORDER BY build_id")
            .fetch_all(&mut db)
            .await
            .unwrap();
    assert_eq!(
        modes,
        [
            ("build-kept".to_string(), "ask_for_approval".to_string()),
            ("build-new".to_string(), "accept_edits".to_string()),
        ]
    );
    let lifecycle: i64 = sqlx::query_scalar("SELECT count(*) FROM lifecycle_state")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(lifecycle, 2, "the failed lifecycle insert rolled back");
}
