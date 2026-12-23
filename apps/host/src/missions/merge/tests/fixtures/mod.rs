use std::{
    fs,
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::Arc,
    time::Duration,
};

use reylo::sqlx::{self, SqliteConnection};
use serde_json::{Value, json};
use tokio::{
    net::TcpListener,
    sync::watch,
    task::JoinHandle,
    time::{sleep, timeout},
};
use uuid::Uuid;

use crate::{
    lifecycle_contract::ReviewInput,
    missions::merge::{self, RepairOutcome},
};

pub fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(repo)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@localhost",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?} {:?}", out.stderr);
    String::from_utf8(out.stdout).unwrap().trim_end().into()
}

pub struct Fixture {
    pub root: PathBuf,
    pub cases: Value,
    pub input: ReviewInput,
}

impl Fixture {
    pub fn new(variant: &str) -> Self {
        let root = std::env::temp_dir().join(format!("sakti-merge-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let result = Command::new("python3")
            .arg("-B")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/missions/merge/tests/fixtures/git.py"
            ))
            .arg(&root)
            .arg(variant)
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
        let cases: Value = serde_json::from_slice(&result.stdout).unwrap();
        let input = serde_json::from_value(cases["passed_review"].clone()).unwrap();
        Self { root, cases, input }
    }

    pub fn repo(&self, i: usize) -> PathBuf {
        self.root.join(i.to_string())
    }
    pub fn head(&self, i: usize) -> String {
        git(&self.repo(i), &["rev-parse", "refs/heads/main"])
    }
    pub async fn db(&self) -> SqliteConnection {
        use crate::builds::db::{self, Policy};

        db::connect_sqlite(&self.root.join("host.sqlite3"), Policy::Merge)
            .await
            .unwrap()
    }
    pub async fn count(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM lifecycle_merged_projects")
            .fetch_one(&mut self.db().await)
            .await
            .unwrap()
    }
    pub async fn phase(&self) -> String {
        sqlx::query_scalar("SELECT phase FROM lifecycle_state")
            .fetch_one(&mut self.db().await)
            .await
            .unwrap()
    }

    pub fn command(&self) -> Value {
        json!({"request_id":Uuid::new_v4().to_string(),"review_id":self.input.review_id})
    }

    pub async fn server(&self, mode: &str) -> Http {
        let repo = self.repo(1);
        let mode = mode.to_owned();
        let port: merge::RepairPort = Arc::new(move |request, _stop| {
            assert_eq!(request.leader.configuration.agent_id, "fixture");
            assert_eq!(request.evidence.paths, ["data.json"]);
            assert_eq!(request.project_id, request.input.projects[1].project_id);
            let p = &request.input.projects[1];
            let tree = git(
                &repo,
                &["rev-parse", &format!("{}^{{tree}}", p.mission_commit)],
            );
            let candidate = git(
                &repo,
                &[
                    "commit-tree",
                    &tree,
                    "-p",
                    &p.target_commit,
                    "-p",
                    &p.mission_commit,
                    "-m",
                    "fixture repair",
                ],
            );
            let evidence_id = request.evidence_id(&candidate).unwrap();
            let reply = match mode.as_str() {
                "decline" => RepairOutcome::RequiresReview {
                    reason: "contract changed".into(),
                },
                "forged" => RepairOutcome::Equivalent {
                    candidate_commit: candidate,
                    evidence_id: "trust me".into(),
                },
                _ => RepairOutcome::Equivalent {
                    candidate_commit: candidate,
                    evidence_id,
                },
            };
            Box::pin(async move { Ok(reply) })
        });
        let service = merge::open(self.root.clone(), port).await.unwrap();
        Http::new(service, &self.input.build.mission_id).await
    }

    pub async fn barrier(&self, stage: &str) -> Barrier {
        const CHILD: &str = "missions::merge::tests::merge_process_child";
        let reached = self.root.join("reached");
        assert!(!reached.exists(), "stale Merge checkpoint");
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", CHILD, "--nocapture"])
            .env("SAKTI_MERGE_CHILD_STAGE", stage)
            .env("SAKTI_MERGE_CHILD_ROOT", &self.root)
            .env("SAKTI_MERGE_CHILD_CASES", self.cases.to_string())
            .spawn()
            .unwrap();
        let mut barrier = Barrier(child);
        timeout(Duration::from_secs(45), async {
            // A stale --exact filter is a successful zero-test run, not a crash.
            // Wait for the full marker: checkpoint() creates it before writing.
            while fs::read_to_string(&reached).ok().as_deref() != Some(stage) {
                assert!(
                    barrier.0.try_wait().unwrap().is_none(),
                    "{CHILD} exited before reaching {stage}"
                );
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{CHILD} did not reach {stage}"));
        barrier
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if std::env::var_os("SAKTI_MERGE_CHILD_ROOT").is_none() {
            fs::remove_dir_all(&self.root).unwrap();
        }
    }
}

pub struct Barrier(Child);
impl Barrier {
    pub fn crash(mut self) {
        self.0.kill().unwrap();
        assert_eq!(self.0.wait().unwrap().signal(), Some(libc::SIGKILL));
    }

    pub fn release(mut self, root: &Path) {
        fs::write(root.join("release"), "").unwrap();
        assert!(self.0.wait().unwrap().success());
    }
}

impl Drop for Barrier {
    fn drop(&mut self) {
        if self.0.try_wait().unwrap().is_none() {
            self.0.kill().unwrap();
            self.0.wait().unwrap();
        }
    }
}

pub struct Http {
    base: String,
    client: reqwest::Client,
    server: JoinHandle<()>,
    stop: watch::Sender<bool>,
    worker: JoinHandle<Result<(), String>>,
}

impl Http {
    async fn new(service: merge::Service, mid: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = merge::router(service.clone());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let (stop, rx) = watch::channel(false);
        let worker = tokio::spawn(async move { service.run_pending(rx).await });
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap();
        Self {
            base: format!("http://{addr}/v1/missions/{mid}/merge"),
            client,
            server,
            stop,
            worker,
        }
    }

    async fn reply(&self, req: reqwest::RequestBuilder, expected: u16) -> Value {
        let response = req.send().await.unwrap();
        assert_eq!(response.headers()["cache-control"], "no-store");
        let status = response.status().as_u16();
        let body: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
        assert_eq!(status, expected, "{body}");
        body
    }

    pub async fn post(&self, suffix: &str, body: &Value, expected: u16) -> Value {
        let req = self
            .client
            .post(format!("{}{suffix}", self.base))
            .header("content-type", "application/json")
            .body(body.to_string());
        let reply = self.reply(req, expected).await;
        if expected < 300 {
            assert_eq!(reply, json!({"request_id":body["request_id"]}));
        }
        reply
    }

    pub async fn get(&self) -> Value {
        self.reply(self.client.get(&self.base), 200).await
    }

    pub async fn settled(&self) -> Value {
        timeout(Duration::from_secs(60), async {
            loop {
                assert!(!self.worker.is_finished(), "merge pump terminated");
                let snapshot = self.get().await;
                if !matches!(snapshot["state"].as_str(), Some("queued" | "running"))
                    && snapshot["projects"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|p| p["state"] != "merging")
                {
                    return snapshot;
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap()
    }

    pub async fn stop(self) {
        self.stop.send(true).unwrap();
        self.worker.await.unwrap().unwrap();
        self.server.abort();
    }
}
