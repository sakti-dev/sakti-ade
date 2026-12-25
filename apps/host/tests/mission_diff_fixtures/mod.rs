//! Isolated Host, actual Mission + Gate + Build tables and a linked Git worktree.
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use reylo::sqlx::{
    self, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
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
    #[allow(
        dead_code,
        reason = "Used by standalone Worker fixtures with their own schema setup"
    )]
    pub fn new() -> Self {
        Self::new_in(&std::env::temp_dir())
    }

    #[allow(
        dead_code,
        reason = "Used by standalone Worker fixtures with their own schema setup"
    )]
    pub fn new_in(parent: &Path) -> Self {
        Self::seed(parent, false)
    }

    #[allow(dead_code, reason = "Used by Mission Diff tests with the full schema")]
    pub fn migrated() -> Self {
        Self::migrated_in(&std::env::temp_dir())
    }

    #[allow(dead_code, reason = "Shared by standalone Mission and Worker tests")]
    pub fn migrated_in(parent: &Path) -> Self {
        Self::seed(parent, true)
    }

    fn seed(parent: &Path, migrated: bool) -> Self {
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
        let db_path = data.join("host.sqlite3");
        let seed_base = base.clone();
        let seed_branch = branch.clone();
        let seed_location = location.to_string();
        let seed_tree_stamp = stamp(&tree);
        let seed_tree_path = tree.to_str().unwrap().to_owned();
        // Fixture creation stays synchronous for existing callers, including inside Tokio tests.
        std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async move {
                    if migrated {
                        fs::File::create_new(&db_path).unwrap();
                        crate::db::migrate::prepare(&db_path).await.unwrap();
                    }
                    let db = SqlitePoolOptions::new()
                        .max_connections(1)
                        .connect_with(
                            SqliteConnectOptions::new()
                                .filename(db_path)
                                .create_if_missing(true)
                                .foreign_keys(true),
                        )
                        .await
                        .unwrap();
                    if !migrated {
                        for schema in [
                            include_str!("../fixtures/schema/plan.sql"),
                            include_str!("../fixtures/schema/missions.sql"),
                            include_str!("../fixtures/schema/delivery-gate.sql"),
                            include_str!("../fixtures/schema/build.sql"),
                            include_str!("../fixtures/schema/diffs.sql"),
                            include_str!("../fixtures/schema/project-onboarding.sql"),
                        ] {
                            sqlx::raw_sql(schema).execute(&db).await.unwrap();
                        }
                    }
                    sqlx::raw_sql(
                        "INSERT INTO mission_proposals VALUES(1,'proposal','origin',1);
                         INSERT INTO mission_revisions VALUES('proposal',1,'{}','{}');",
                    )
                    .execute(&db)
                    .await
                    .unwrap();
                    sqlx::query(
                        "INSERT INTO mission_approvals VALUES(1,?,'proposal',1,'chat','{}','{}')",
                    )
                    .bind(MISSION)
                    .execute(&db)
                    .await
                    .unwrap();
                    sqlx::query("INSERT INTO mission_members VALUES(?,0,?,'{}')")
                        .bind(MISSION)
                        .bind(PROJECT)
                        .execute(&db)
                        .await
                        .unwrap();
                    sqlx::query("INSERT INTO mission_delivery_gate VALUES(?,1,1,?)")
                        .bind(MISSION)
                        .bind(BUILD)
                        .execute(&db)
                        .await
                        .unwrap();
                    sqlx::query("INSERT INTO build_authorizations(build_id,mission_id,revision,specification,state,error) VALUES(?,?,1,'{}','ready',NULL)")
                        .bind(BUILD)
                        .bind(MISSION)
                        .execute(&db)
                        .await
                        .unwrap();
                    sqlx::query(
                        "INSERT INTO build_members
                         (build_id,project_id,base_branch,base_commit,branch,location,
                          directory_id,path,state)
                         VALUES(?,?,'refs/heads/main',?,?,?,?,?,'ready')",
                    )
                    .bind(BUILD)
                    .bind(PROJECT)
                    .bind(seed_base)
                    .bind(seed_branch)
                    .bind(seed_location)
                    .bind(seed_tree_stamp)
                    .bind(seed_tree_path)
                    .execute(&db)
                    .await
                    .unwrap();
                    db.close().await;
                });
        })
        .join()
        .unwrap();
        Self {
            data,
            project,
            tree,
            base,
            temp,
        }
    }

    pub async fn db(&self) -> SqlitePool {
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(self.data.join("host.sqlite3"))
                    .create_if_missing(true)
                    .foreign_keys(true),
            )
            .await
            .unwrap()
    }

    pub async fn serve(&self) -> Http {
        Http::new(mission_diffs::router(self.data.clone())).await
    }

    pub async fn wakes(&self) -> Vec<mission_diffs::PendingWake> {
        mission_diffs::pending_wakes(&self.data).await.unwrap()
    }

    pub async fn counts(&self) -> (i64, i64, i64) {
        let db = self.db().await;
        let counts = sqlx::query_as(
            "SELECT count(*),coalesce(sum(active),0),
             (SELECT count(*) FROM mission_diff_pending_wakes) FROM mission_diff_incidents",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        db.close().await;
        counts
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
