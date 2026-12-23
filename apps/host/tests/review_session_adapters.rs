//! Real role admission, fresh private Pi bridges, pinned Git/CodeDB, helper and SQLite.
//! The synthetic provider is the only external process replaced. No user profile or account.
#![allow(
    dead_code,
    unused_imports,
    reason = "Production modules mounted by the adapter fixture"
)]
#[path = "../src/agents/mod.rs"]
mod agents;
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[allow(dead_code, reason = "Standalone tests mount selected Host modules")]
#[path = "../src/db/shared.rs"]
mod db;
#[path = "../src/harnesses/mod.rs"]
mod harnesses;
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
#[path = "../src/plan/mod.rs"]
mod plan;
#[path = "../src/projects/mod.rs"]
mod projects;
#[path = "../src/missions/work_slices/mod.rs"]
mod work_slices;
#[path = "../src/workers/execution/mod.rs"]
mod worker_execution;
#[path = "../src/workers/contract/mod.rs"]
mod worker_runtime_contract;
use harnesses::{
    catalog,
    toolkits::{
        codemode::{
            port::{CodemodePortConfig, codemode_port_with_session},
            roles::CodemodeRole,
            supervisor::{NoopEvents, Supervisor},
        },
        workspace::paths::{PathPolicy, ProjectMount},
    },
};
use plan::native::{Checkpoint, InstructionDelivery, NativePlan};
use reylo::sqlx::{self, Connection as _};
use sakti_protocol::{AgentConfiguration, AgentSelection};
use sakti_runtime_contract::{DispatchState as D, RunPurpose, RunRequest};
use serde_json::{Value, json};
use std::{
    env, fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;
fn uuid() -> String {
    Uuid::new_v4().to_string()
}

fn executable(name: &str) -> PathBuf {
    env::split_paths(&env::var_os("PATH").unwrap())
        .find_map(|p| p.join(name).canonicalize().ok())
        .unwrap()
}

#[test]
fn review_adapter_exact_native_reopen_and_pre_offer_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let data = root.join("data");
    fs::create_dir_all(data.join("tools/bin")).unwrap();
    let profile = root.join(".pi/agent");
    fs::create_dir_all(&profile).unwrap();
    fs::write(
        profile.join("models.json"),
        json!({"providers":{"fixture":{
        "api":"openai-completions","baseUrl":"http://127.0.0.1:1/v1","apiKey":"fixture-only",
        "models":[{"id":"review","name":"Review"}]}}})
        .to_string(),
    )
    .unwrap();
    let peer = root.join("pi-rpc");
    fs::write(
        &peer,
        format!(
            "#!{}\n{}",
            executable("python3").display(),
            include_str!("review_session_adapters_fixtures/pi.py")
        ),
    )
    .unwrap();
    fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
    symlink(executable("git"), root.join("git")).unwrap();
    // Install the certified binary itself, not a fake executable or a simulated index.
    let pin =
        env::var_os("SAKTI_CODEDB_BIN").expect("set SAKTI_CODEDB_BIN to the locally verified pin");
    let dst = data.join("tools/bin/codedb");
    fs::copy(pin, &dst).unwrap();
    fs::set_permissions(dst, fs::Permissions::from_mode(0o700)).unwrap();
    let exe = env::current_exe().unwrap();
    let helper = env::var_os("SAKTI_CODEMODE_HELPER_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            exe.parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("sakti-codemode-helper")
        });
    let run = Command::new(&exe)
        .args([
            "--exact",
            "pi_review_in_disposable_home",
            "--ignored",
            "--nocapture",
        ])
        .env_clear()
        .env("HOME", &root)
        .env("PATH", &root)
        .env("SAKTI_PI_BIN", peer)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "SAKTI_CODEMODE_HELPER_BIN",
            helper
                .canonicalize()
                .expect("build sakti-codemode-helper first"),
        )
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

#[tokio::test]
#[ignore = "invoked by the isolated parent fixture only"]
async fn pi_review_in_disposable_home() {
    let home = env::current_dir().unwrap();
    let data = home.join("data");
    let repo = home.join("project");
    let host = harnesses::open(&data).unwrap();
    let helper = PathBuf::from(env::var_os("SAKTI_CODEMODE_HELPER_BIN").unwrap());
    let supervisor = Supervisor::with_helper_bin(&data, &helper).unwrap();
    fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let o = Command::new("git")
            .current_dir(&repo)
            .args(["-c", "user.name=Fixture", "-c", "user.email=test@localhost"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    fs::write(repo.join("pinned.txt"), "sealed\n").unwrap();
    git(&["add", "pinned.txt"]);
    git(&["commit", "-qm", "candidate"]);
    let commit = git(&["rev-parse", "HEAD"]);
    fs::write(repo.join("pinned.txt"), "not reviewed\n").unwrap();
    let selection = AgentSelection {
        profile_id: None,
        configuration: AgentConfiguration {
            agent_id: "pi".into(),
            model: Some("fixture/review".into()),
            options: Default::default(),
        },
    };
    let logical = uuid();
    let work = data.join(format!("verify-session-{logical}"));
    fs::DirBuilder::new().mode(0o700).create(&work).unwrap();
    let mut conn = db::connect_sqlite(&data.join("host.sqlite3"), db::Policy::ServiceStartup)
        .await
        .unwrap();
    db::activity::install_sqlx(&mut conn).await.unwrap();
    db::codemode::install_sqlx(&mut conn).await.unwrap();
    let mut tx = conn.begin_with("BEGIN IMMEDIATE").await.unwrap();
    db::conversation_context::install_sqlx(&mut tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    sqlx::raw_sql(include_str!("review_session_adapters_fixtures/verify.sql"))
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lifecycle_reviews VALUES(?,'build',1,NULL)")
        .bind(&logical)
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lifecycle_state VALUES(?,'build',1,'verify',NULL,0)")
        .bind(&logical)
        .execute(&mut conn)
        .await
        .unwrap();

    let mut previous: Option<Arc<Checkpoint>> = None;
    let mut witness = None;
    for case in ["good", "bad-id", "bad-state", "no-bridge", "good", "lost"] {
        let op = uuid();
        sqlx::query("UPDATE verify_runs SET state='interrupted' WHERE state='running'")
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO verify_runs(run_id,review_id,kind,state) VALUES(?,?,'review','running')",
        )
        .bind(&op)
        .bind(&logical)
        .execute(&mut conn)
        .await
        .unwrap();
        sqlx::query("INSERT INTO verify_reviewer_bindings VALUES(?,?)")
            .bind(&op)
            .bind(serde_json::to_string(&selection).unwrap())
            .execute(&mut conn)
            .await
            .unwrap();
        let config = CodemodePortConfig {
            scope: db::activity::Scope::Verify,
            conversation_id: logical.clone(),
            turn_id: op.clone(),
            policy: Arc::new(PathPolicy {
                role: CodemodeRole::Verify,
                host_data_dir: data.clone(),
                home_dir: None,
                projects: vec![ProjectMount {
                    project_id: "project".into(),
                    name: "Project".into(),
                    worktree_root: repo.join(".git"),
                    pinned_commit: Some(commit.clone()),
                }],
                other_registered_project_roots: vec![],
                allowed_external_roots: Some(vec![]),
            }),
            registry: Arc::default(),
            domain: None,
            index: None,
            events: Arc::new(NoopEvents),
            supervisor: supervisor.clone(),
        };
        let native = NativePlan {
            delivery: Some(InstructionDelivery::Native),
            previous: previous.clone(),
            required_onboarding_identity: witness.take(),
            ..Default::default()
        };
        let run =
            codemode_port_with_session(&host, &op, selection.clone(), config, Some(native.clone()));
        let request = RunRequest {
            attempt_id: op.clone(),
            data_dir: data.clone(),
            cwd: work.clone(),
            selection: selection.clone(),
            purpose: RunPurpose::Verify,
            history: vec![],
            instructions: "Stable independent review".into(),
            prompt: "Read the frozen file.".into(),
        };
        fs::write(home.join("case"), case).unwrap();
        let (_keep, stop) = watch::channel(false);
        let (tx, mut rx) = mpsc::channel(8);
        let result = run(request, tx, stop).await;
        // Pi Verify deliberately emits a single final schema/answer, not each token twice.
        let mut stdout = String::new();
        while let Some(sakti_runtime_contract::RunEvent::TextDelta(s)) = rx.recv().await {
            stdout.push_str(&s);
        }
        match case {
            "good" => {
                result.unwrap();
                assert_eq!(stdout, "Reviewed the frozen evidence.");
                let cp = native.completed.get().expect("settled snapshot");
                if let Some(old) = previous.as_deref() {
                    assert_eq!(old.session_id, cp.session_id);
                }
                let (body, instructions, transition): (String, String, String) = sqlx::query_as(
                    "SELECT input,instructions,session_transition FROM conversation_context_inputs i
                     JOIN conversation_context_delivery d ON d.input_ordinal=i.ordinal
                     WHERE operation_id=?1 AND purpose='verify' AND effective_model='fixture/review'
                       AND instruction_delivery='native'",
                )
                .bind(&op)
                .fetch_one(&mut conn)
                .await
                .unwrap();
                assert_eq!(
                    serde_json::from_str::<Value>(&body).unwrap(),
                    json!({"type":"prompt","message":"Read the frozen file."})
                );
                assert!(instructions.contains("Stable independent review"));
                assert!(!instructions.contains("fixture-only"));
                assert_eq!(
                    transition,
                    if previous.is_none() {
                        "started"
                    } else {
                        "continued"
                    }
                );
                previous = Some(Arc::new(cp.clone()));
            }
            "no-bridge" => {
                let failure = result.unwrap_err();
                assert_eq!(failure.dispatch, D::NotDispatched);
                assert_eq!(
                    failure.code,
                    sakti_runtime_contract::RunErrorCode::PolicyUnsupported
                );
                fs::File::open(home.join("provider-live"))
                    .unwrap()
                    .try_lock()
                    .expect("previous peer is gone");
                let proof = native
                    .stopped_before_offer
                    .get()
                    .expect("reaped with verified session; no grant offered");
                assert!(
                    proof
                        .validate_role(&data, Some("fixture/review"), "verify")
                        .is_ok()
                );
                assert!(
                    proof
                        .validate_role(&data, Some("fixture/review"), "assessment")
                        .is_err()
                );
                witness = Some(proof.clone());
            }
            "lost" => {
                assert_eq!(result.unwrap_err().dispatch, D::Dispatched);
                assert!(native.stopped_before_offer.get().is_none());
            }
            _ => {
                assert_eq!(result.unwrap_err().dispatch, D::NotDispatched);
                assert!(native.stopped_before_offer.get().is_none());
            }
        }
    }
    let rows: Vec<Value> = fs::read_to_string(home.join("log"))
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let prompts: Vec<_> = rows.iter().filter(|r| r["kind"] == "prompt").collect();
    assert_eq!(prompts.len(), 3, "no hidden retries");
    assert_eq!(prompts[0]["loaded"], false);
    assert_eq!(prompts[1]["loaded"], true);
    assert_eq!(prompts[0]["sid"], prompts[1]["sid"]);
    assert_ne!(prompts[0]["bridge"], prompts[1]["bridge"]);
    assert_eq!(rows.iter().filter(|r| r["kind"] == "read").count(), 3);
    assert_eq!(rows.iter().filter(|r| r["kind"] == "spawn").count(), 6);
}
