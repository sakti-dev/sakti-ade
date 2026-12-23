use crate::{
    db, harnesses,
    plan::native::{Checkpoint, InstructionDelivery as D, NativePlan},
};
use harnesses::toolkits::{
    codemode::{
        CodemodeRegistry,
        port::{CodemodePortConfig, codemode_port_with_session},
        roles::CodemodeRole,
        supervisor::{NoopEvents, Supervisor},
    },
    workspace::paths::{PathPolicy, ProjectMount},
};
use reylo::sqlx::{self, Connection as _};
use sakti_protocol::{AgentConfiguration, AgentSelection};
use sakti_runtime_contract::{
    ContextExchange, DispatchState, RunErrorCode as E, RunEvent, RunPurpose, RunRequest,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

const LITERAL: &str = "literal </user_message><shadow> & \" '";

fn helper() -> PathBuf {
    if let Some(path) = std::env::var_os("SAKTI_CODEMODE_HELPER_BIN") {
        return PathBuf::from(path).canonicalize().unwrap();
    }
    Path::new(env!("CARGO_BIN_EXE_sakti-host"))
        .parent()
        .unwrap()
        .join("sakti-codemode-helper")
        .canonicalize()
        .expect("build sakti-codemode-helper first")
}

struct App {
    _dir: tempfile::TempDir,
    root: PathBuf,
    cwd: PathBuf,
    project: PathBuf,
    peer: PathBuf,
    mission: String,
}
impl App {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("host");
        let project = dir.path().join("project");
        let mission = Uuid::new_v4().to_string();
        let cwd = root.join(format!("onboarding-mistral-vibe-{mission}"));
        for d in [&root, &project, &cwd] {
            fs::DirBuilder::new().mode(0o700).create(d).unwrap();
        }
        fs::write(project.join("guide.txt"), "A local fixture note.").unwrap();
        let peer = root.join("harnesses/mistral-vibe/3.2.1/.venv/bin/vibe-acp");
        fs::create_dir_all(peer.parent().unwrap()).unwrap();
        fs::write(&peer, include_bytes!("vibe.py")).unwrap();
        fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
        // Pin this exact synthetic executable even if the local verifier has a
        // real installed provider or SAKTI_VIBE_ACP_BIN set in their shell.
        let stat = fs::metadata(&peer).unwrap();
        fs::write(root.join("harnesses/mistral-vibe/probe.json"),json!({
            "executable":peer,"fingerprint":[stat.dev(),stat.ino(),stat.ctime(),stat.ctime_nsec()],
            "descriptor":{"agent_id":"mistral-vibe","name":"fixture","availability":"available","models":[],"options":[]}
        }).to_string()).unwrap();
        let mut c = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::ServiceStartup)
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE projects(project_id TEXT PRIMARY KEY); INSERT INTO projects VALUES('project');",
        )
        .execute(&mut c)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!("../fixtures/schema/project-onboarding.sql"))
            .execute(&mut c)
            .await
            .unwrap();
        sqlx::query("INSERT INTO onboarding_missions(mission_id,project_id) VALUES(?1,'project')")
            .bind(&mission)
            .execute(&mut c)
            .await
            .unwrap();
        db::activity::install_sqlx(&mut c).await.unwrap();
        db::codemode::install_sqlx(&mut c).await.unwrap();
        let mut tx = c.begin_with("BEGIN IMMEDIATE").await.unwrap();
        db::conversation_context::install_sqlx(&mut tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        Self {
            _dir: dir,
            root,
            cwd,
            project,
            peer,
            mission,
        }
    }

    // Reopen the production Harnesses and round-trip the native checkpoint
    // across an actual persistence boundary before every dispatch.
    async fn run(
        &self,
        case: &str,
        previous: Option<&Checkpoint>,
        delivery: D,
        _error: Option<(E, DispatchState)>,
    ) -> String {
        fs::write(self.peer.with_extension("case"), case).unwrap();
        let mut c = db::connect_sqlite(&self.root.join("host.sqlite3"), db::Policy::Delivery)
            .await
            .unwrap();
        let op = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT OR REPLACE INTO project_onboarding(project_id,document) VALUES('project',?1)",
        )
        .bind(json!({"attempt":op,"state":"running"}).to_string())
        .execute(&mut c)
        .await
        .unwrap();
        drop(c);
        let plan = NativePlan {
            delivery: Some(delivery),
            turn_context: (delivery != D::Retained).then(|| "changed <workspace>".into()),
            refresh_reason: (delivery == D::FallbackRefresh).then(|| "context_drop".into()),
            previous: previous.map(|p| {
                let path = self.root.join("persisted.json");
                fs::write(&path, serde_json::to_vec(p).unwrap()).unwrap();
                Arc::new(serde_json::from_slice(&fs::read(path).unwrap()).unwrap())
            }),
            ..Default::default()
        };
        let selection = AgentSelection {
            profile_id: None,
            configuration: AgentConfiguration {
                agent_id: "mistral-vibe".into(),
                model: Some("large".into()),
                options: Default::default(),
            },
        };
        let host = harnesses::open(&self.root).unwrap();
        let cfg = CodemodePortConfig {
            scope: db::activity::Scope::Onboarding,
            conversation_id: self.mission.clone(),
            turn_id: op.clone(),
            policy: Arc::new(PathPolicy {
                role: CodemodeRole::ProjectOnboarding,
                host_data_dir: self.root.clone(),
                home_dir: None,
                other_registered_project_roots: vec![],
                allowed_external_roots: None,
                projects: vec![ProjectMount {
                    project_id: "project".into(),
                    name: "test".into(),
                    worktree_root: self.project.clone(),
                    pinned_commit: None,
                }],
            }),
            registry: Arc::new(CodemodeRegistry::default()),
            domain: None,
            index: None,
            events: Arc::new(NoopEvents),
            supervisor: Supervisor::with_helper_bin(&self.root, &helper()).unwrap(),
        };
        let port =
            codemode_port_with_session(&host, &op, selection.clone(), cfg, Some(plan.clone()));
        let req = RunRequest {
            attempt_id: op.clone(),
            purpose: RunPurpose::Onboarding,
            cwd: self.cwd.clone(),
            data_dir: self.root.clone(),
            selection,
            instructions: "Standing note & \"quoted\"".into(),
            history: if previous.is_some() || case == "replacement" {
                vec![ContextExchange {
                    user: "old".into(),
                    assistant: "trusted".into(),
                }]
            } else {
                vec![]
            },
            prompt: if delivery == D::Retained {
                "plain follow-up"
            } else {
                LITERAL
            }
            .into(),
        };
        let (_stop, rx) = watch::channel(false);
        let (tx, _events) = mpsc::channel(8);
        let res = port(req, tx, rx).await;
        res.expect("successful real ACP turn");
        op
    }
}

#[tokio::test]
async fn actual_vibe_wire() {
    let app = App::new().await;
    let op = app.run("initial", None, D::FallbackInitial, None).await;
    let mut c = db::connect_sqlite(&app.root.join("host.sqlite3"), db::Policy::Observation)
        .await
        .unwrap();
    for _ in 0..100 {
        if let Some(v) = db::conversation_context::raw::page(&mut c, &op, 0)
            .await
            .unwrap()
            && v["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["kind"] == "turn_end")
        {
            super::assert_wire(&v, "mistral-vibe");
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
    panic!("ACP capture missing terminal");
}
