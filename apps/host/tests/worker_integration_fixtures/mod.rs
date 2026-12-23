use crate::{
    lifecycle_contract::{BuildKey, CompletedAttempt, IntegrationReceipt},
    worker_integration::{self as wi, LeaderPort, Notice, Service},
};
use reylo::sqlx::{self, SqliteConnection};
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::TcpListener, sync::watch, task::JoinHandle};
use uuid::Uuid;

pub const CASES: &str = include_str!("../../src/missions/contract/fixtures/cases.json");
pub type Log = Arc<Mutex<Vec<Notice>>>;

pub fn recording(log: Log) -> LeaderPort {
    Arc::new(move |notice, _| {
        log.lock().unwrap().push(notice);
        Box::pin(async { Ok(()) })
    })
}

pub fn git(tree: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(tree)
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@localhost",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

pub struct Fixture {
    pub root: PathBuf,
    pub data: PathBuf,
    pub tree: PathBuf,
    pub worker: PathBuf,
    pub build: BuildKey,
    pub completed: CompletedAttempt,
    pub log: Log,
}

impl Fixture {
    pub fn new(mode: &str) -> Self {
        let root = env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("wi-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        assert!(
            Command::new("python3")
                .arg(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/worker_integration_fixtures/git.py"
                ))
                .arg(&root)
                .arg(mode)
                .status()
                .unwrap()
                .success()
        );
        let cases: Value = serde_json::from_str(CASES).unwrap();
        let build: BuildKey = serde_json::from_value(cases["build"].clone()).unwrap();
        let mut completed: CompletedAttempt =
            serde_json::from_value(cases["completed"].clone()).unwrap();
        let data = root.join("data");
        let mission = data.join("missions").join(&build.mission_id);
        let tree = mission.join("worktrees").join(&completed.key.project_id);
        let worker = mission.join("workers").join(&completed.key.attempt_id);
        if mode != "diff" {
            completed.base_commit = git(&tree, &["rev-parse", "refs/heads/main"]);
            completed.result_commit = git(&worker, &["rev-parse", "HEAD"]);
        }
        Self {
            root,
            data,
            tree,
            worker,
            build,
            completed,
            log: Log::default(),
        }
    }

    pub fn expected(&self) -> IntegrationReceipt {
        let cases: Value = serde_json::from_str(CASES).unwrap();
        let mut receipt: IntegrationReceipt =
            serde_json::from_value(cases["integrated"].clone()).unwrap();
        receipt
            .previous_mission_commit
            .clone_from(&self.completed.base_commit);
        receipt
            .mission_commit
            .clone_from(&self.completed.result_commit);
        receipt
    }

    pub async fn db(&self) -> SqliteConnection {
        crate::db::connect_sqlite(&self.data.join("host.sqlite3"), crate::db::Policy::Delivery)
            .await
            .unwrap()
    }

    pub async fn count(&self, from: &'static str) -> i64 {
        // These clauses are fixed test assertions, not parameters or HTTP inputs.
        let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new("SELECT count(*) FROM ");
        query.push(from);
        query
            .build_query_scalar()
            .fetch_one(&mut self.db().await)
            .await
            .unwrap()
    }

    pub async fn execute(&self, sql: &'static str) {
        sqlx::raw_sql(sql)
            .execute(&mut self.db().await)
            .await
            .unwrap();
    }

    pub async fn ready(&self) -> bool {
        self.count(
            "lifecycle_integrations JOIN lifecycle_current_workers
             USING(build_id,slice_id,attempt_id,project_id) WHERE slice_id='api'",
        )
        .await
            == 1
    }

    pub async fn open(&self) -> Service {
        wi::open(self.data.clone(), recording(self.log.clone()))
            .await
            .unwrap()
    }

    pub async fn park(&self) {
        self.execute(
            "INSERT OR IGNORE INTO lifecycle_state(build_id,phase,round,version)
             SELECT build_id,'build',1,1 FROM build_authorizations;
             UPDATE lifecycle_state SET resume_required=1,version=version+1;",
        )
        .await;
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub async fn wait(predicate: impl AsyncFn() -> bool) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while !predicate().await {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("condition not reached");
}

pub struct Pump(watch::Sender<bool>, JoinHandle<Result<(), String>>);

impl Pump {
    pub fn done(&self) -> bool {
        self.1.is_finished()
    }
    pub fn start(s: Service) -> Self {
        let (tx, rx) = watch::channel(false);
        Self(tx, tokio::spawn(async move { s.run_pending(rx).await }))
    }

    pub async fn stop(self) -> Result<(), String> {
        drop(self.0); // A closed channel must also stop a supervised service.
        tokio::time::timeout(Duration::from_secs(10), self.1)
            .await
            .unwrap()
            .unwrap()
    }
}

pub struct Http {
    pub client: reqwest::Client,
    pub url: String,
    server: JoinHandle<()>,
}

impl Http {
    pub async fn new(f: &Fixture, service: Service) -> Self {
        let app = wi::router(service).merge(crate::mission_diffs::router(f.data.clone()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        Self {
            client,
            url: format!("http://{addr}/v1/missions/{}", f.build.mission_id),
            server,
        }
    }

    pub async fn check(&self, req: reqwest::RequestBuilder, status: u16) -> Value {
        let r = req.send().await.unwrap();
        assert_eq!(r.headers()["cache-control"], "no-store");
        assert_eq!(r.status().as_u16(), status);
        serde_json::from_slice(&r.bytes().await.unwrap()).unwrap()
    }

    pub async fn read(&self) -> Value {
        self.check(
            self.client.get(format!("{}/worker-integrations", self.url)),
            200,
        )
        .await
    }

    pub async fn retry(&self, attempt: &str, id: &str, status: u16) -> Value {
        let url = format!("{}/worker-integrations/{attempt}/retry", self.url);
        self.check(
            self.client
                .post(url)
                .header("content-type", "application/json")
                .body(json!({ "request_id": id }).to_string()),
            status,
        )
        .await
    }
}

impl Drop for Http {
    fn drop(&mut self) {
        self.server.abort();
    }
}
