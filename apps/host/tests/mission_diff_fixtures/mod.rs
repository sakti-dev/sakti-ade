//! Isolated Host, actual Mission + Gate + Build tables and a linked Git worktree.
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use tokio::{net::TcpListener, task::JoinHandle};
use uuid::Uuid;

use crate::mission_diffs;

pub const MISSION: &str = "add01234-0000-4000-8000-000000000001";
pub const PROJECT: &str = "bdd01234-0000-4000-8000-000000000002";
pub const BUILD: &str = "cdd01234-0000-4000-8000-000000000003";
pub const OTHER: &str = "ddd01234-0000-4000-8000-000000000004";

pub fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=Mission fixture",
            "-c",
            "user.email=fixture@localhost",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {:?}", output.stderr);
    String::from_utf8(output.stdout).unwrap().trim_end().into()
}

fn stamp(path: &Path) -> String {
    let meta = path.metadata().unwrap();
    format!("{}:{}", meta.dev(), meta.ino())
}

pub struct Fixture {
    pub data: PathBuf,
    pub project: PathBuf,
    pub tree: PathBuf,
    pub base: String,
    temp: PathBuf,
}

impl Fixture {
    pub fn new() -> Self {
        Self::new_in(&std::env::temp_dir())
    }

    pub fn new_in(parent: &Path) -> Self {
        let temp = parent.join(format!("sakti-diff-{}", Uuid::new_v4()));
        fs::create_dir(&temp).unwrap();
        let temp = temp.canonicalize().unwrap();
        let project = temp.join("repo");
        let data = temp.join("data");
        let tree = data
            .join("missions")
            .join(MISSION)
            .join("worktrees")
            .join(PROJECT);
        fs::create_dir_all(tree.parent().unwrap()).unwrap();
        fs::create_dir(&project).unwrap();
        git(&project, &["init", "-q", "-b", "main"]);
        fs::write(project.join("tracked"), "base\n").unwrap();
        fs::write(project.join(".gitignore"), "*.ignored\n").unwrap();
        git(&project, &["add", "."]);
        git(&project, &["commit", "-qm", "base"]);
        let base = git(&project, &["rev-parse", "HEAD"]);
        let branch = format!("sakti/m/{MISSION}/{PROJECT}");
        git(
            &project,
            &[
                "worktree",
                "add",
                "-qb",
                &branch,
                tree.to_str().unwrap(),
                &base,
            ],
        );
        let common = project.join(".git");
        let location = json!({
            "root": project, "common": common,
            "root_id": stamp(&project), "common_id": stamp(&common),
        });
        let db = Connection::open(data.join("host.sqlite3")).unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        for schema in [
            include_str!("../../sql/migrations/001b-plan.sql"),
            include_str!("../../sql/migrations/004-missions.sql"),
            include_str!("../../sql/migrations/005-delivery-gate.sql"),
            include_str!("../../sql/migrations/007-build.sql"),
            include_str!("../../sql/migrations/009-diffs.sql"),
            include_str!("../../sql/migrations/startup-project-onboarding.sql"),
        ] {
            db.execute_batch(schema).unwrap();
        }
        db.execute_batch(
            "INSERT INTO mission_proposals VALUES(1,'proposal','origin',1);
             INSERT INTO mission_revisions VALUES('proposal',1,'{}','{}');",
        )
        .unwrap();
        db.execute(
            "INSERT INTO mission_approvals VALUES(1,?,'proposal',1,'chat','{}','{}')",
            [MISSION],
        )
        .unwrap();
        db.execute(
            "INSERT INTO mission_members VALUES(?,0,?,'{}')",
            [MISSION, PROJECT],
        )
        .unwrap();
        db.execute(
            "INSERT INTO mission_delivery_gate VALUES(?,1,1,?)",
            [MISSION, BUILD],
        )
        .unwrap();
        db.execute(
            "INSERT INTO build_authorizations VALUES(?,?,1,'{}','ready',NULL)",
            [BUILD, MISSION],
        )
        .unwrap();
        db.execute(
            "INSERT INTO build_members
             (build_id,project_id,base_branch,base_commit,branch,location,
              directory_id,path,state)
             VALUES(?,?,'refs/heads/main',?,?,?,?,?,'ready')",
            params![
                BUILD,
                PROJECT,
                base,
                branch,
                location.to_string(),
                stamp(&tree),
                tree.to_str().unwrap(),
            ],
        )
        .unwrap();
        Self {
            data,
            project,
            tree,
            base,
            temp,
        }
    }

    pub fn db(&self) -> Connection {
        Connection::open(self.data.join("host.sqlite3")).unwrap()
    }

    pub async fn serve(&self) -> Http {
        Http::new(mission_diffs::router(self.data.clone())).await
    }

    pub async fn wakes(&self) -> Vec<mission_diffs::PendingWake> {
        mission_diffs::pending_wakes(&self.data).await.unwrap()
    }

    pub fn counts(&self) -> (i64, i64, i64) {
        self.db()
            .query_row(
                "SELECT count(*),coalesce(sum(active),0),
                 (SELECT count(*) FROM mission_diff_pending_wakes) FROM mission_diff_incidents",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.temp);
    }
}

pub struct Http {
    base: String,
    client: reqwest::Client,
    task: JoinHandle<()>,
}

impl Http {
    pub async fn new(router: axum::Router) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        Self {
            base: format!("http://{addr}"),
            client,
            task,
        }
    }

    pub async fn get(&self, mission: &str, project: &str, status: u16) -> Value {
        self.route(mission, project, "diff", status).await
    }

    pub async fn route(&self, mission: &str, project: &str, route: &str, status: u16) -> Value {
        self.mission_route(mission, &format!("projects/{project}/{route}"), status)
            .await
    }

    pub async fn mission_route(&self, mission: &str, route: &str, status: u16) -> Value {
        let url = format!("{}/v1/missions/{mission}/{route}", self.base);
        let response = self.client.get(url).send().await.unwrap();
        assert_eq!(response.headers()["cache-control"], "no-store");
        let actual = response.status().as_u16();
        let bytes = response.bytes().await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(actual, status, "{body}");
        body
    }

    pub async fn snapshot(&self) -> Value {
        self.get(MISSION, PROJECT, 200).await
    }

    pub async fn error(&self, status: u16, code: &str) {
        assert_eq!(
            self.get(MISSION, PROJECT, status).await,
            json!({"code":code})
        );
    }
}

impl Drop for Http {
    fn drop(&mut self) {
        self.task.abort();
    }
}
