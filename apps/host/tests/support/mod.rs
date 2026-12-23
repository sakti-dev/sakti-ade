//! Black-box Host helpers. Only legacy fixture setup and schema checks use SQLite.
use std::{
    env,
    fs::{self, File},
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

use reqwest::{Client, Method};
use serde_json::{Value, json};
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(20);

pub fn id() -> String {
    Uuid::new_v4().to_string()
}

pub fn fixture(name: &str) -> Value {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/protocol");
    serde_json::from_slice(&fs::read(dir.join(format!("{name}.json"))).unwrap()).unwrap()
}

pub async fn until(mut condition: impl FnMut() -> bool, description: &str) {
    let end = Instant::now() + WAIT;
    while !condition() {
        assert!(Instant::now() < end, "timed out: {description}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

pub struct Case(pub PathBuf);

impl Case {
    pub fn new() -> Self {
        let root = env::temp_dir().join(format!("sakti-e2e-{}", id()));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        fs::create_dir(root.join("data")).unwrap();
        // A closed search path prevents a user-installed provider from
        // becoming a fallback on a failed preflight. Projects reset PATH.
        let python = executable("python3");
        symlink(&python, root.join("python3")).unwrap();
        symlink(executable("git"), root.join("real-git")).unwrap();
        let case = Self(root);
        case.install_git_shim(include_str!("../fixtures/git-boundary.py"));
        case
    }

    pub fn install_git_shim(&self, source: &str) {
        let python = fs::read_link(self.0.join("python3")).unwrap();
        let boundary = self.0.join("git-boundary");
        fs::write(&boundary, format!("#!{}\n{source}", python.display())).unwrap();
        fs::set_permissions(boundary, fs::Permissions::from_mode(0o700)).unwrap();
        let shell = executable("sh");
        let shim = self.0.join("git");
        fs::write(
            &shim,
            format!(
                r#"#!{}
case " $* " in
    *" worktree add "*|*" rev-parse --verify --end-of-options refs/heads/main^{{commit}} ")
        exec "${{0%/*}}/git-boundary" "$@"
        ;;
esac
exec "${{0%/*}}/real-git" "$@"
"#,
                shell.display()
            ),
        )
        .unwrap();
        fs::set_permissions(shim, fs::Permissions::from_mode(0o700)).unwrap();
    }

    pub fn database(&self) -> PathBuf {
        self.0.join("data/host.sqlite3")
    }

    pub fn events(&self) -> Vec<Value> {
        fs::read_to_string(self.0.join("events"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    pub fn prompts(&self) -> Vec<Value> {
        self.events()
            .into_iter()
            .filter(|row| row["method"] == "session/prompt")
            .collect()
    }

    fn launch(&self) -> Host {
        let log = self.0.join(id());
        let peer =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/services-vibe-acp.py");
        let child = Command::new(env!("CARGO_BIN_EXE_sakti-host"))
            .env_clear()
            .envs(std::env::var_os("SAKTI_CODEDB_BIN").map(|bin| ("SAKTI_CODEDB_BIN", bin)))
            .env("HOME", &self.0)
            .env("TOKIO_WORKER_THREADS", "2")
            .env("PATH", &self.0)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("SAKTI_HOST_ADDR", "127.0.0.1:0")
            .env("SAKTI_HOST_DATA_DIR", self.0.join("data"))
            .env("SAKTI_VIBE_ACP_BIN", peer)
            .current_dir(&self.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(File::create(&log).unwrap())
            .spawn()
            .unwrap();
        Host {
            child,
            log,
            origin: String::new(),
            http: Client::builder()
                .no_proxy()
                .pool_max_idle_per_host(0)
                .timeout(Duration::from_secs(12))
                .build()
                .unwrap(),
        }
    }

    pub async fn start(&self) -> Host {
        let mut h = self.launch();
        until(
            || {
                let log = fs::read_to_string(&h.log).unwrap();
                assert!(h.child.try_wait().unwrap().is_none(), "{log}");
                for line in log.lines() {
                    if let Ok(row) = serde_json::from_str::<Value>(line)
                        && row["fields"]["event"] == "host_started"
                    {
                        h.origin = format!("http://{}", row["fields"]["address"].as_str().unwrap());
                        return true;
                    }
                }
                false
            },
            "host_started",
        )
        .await;
        h
    }

    pub async fn rejects(&self, reason: &str) {
        let mut h = self.launch();
        assert!(!h.wait().await.success());
        let log = fs::read_to_string(&h.log).unwrap();
        assert!(
            log.contains(reason) && !log.contains("host_started"),
            "{log}"
        );
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub struct Host {
    child: Child,
    log: PathBuf,
    pub origin: String,
    http: Client,
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Host {
    async fn wait(&mut self) -> ExitStatus {
        until(|| self.child.try_wait().unwrap().is_some(), "Host exit").await;
        self.child.wait().unwrap()
    }

    pub async fn crash(mut self) {
        self.child.kill().unwrap();
        assert!(!self.wait().await.success());
    }

    pub async fn stop(mut self) {
        // SAFETY: this child is owned here and has not been reaped.
        assert_eq!(
            unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) },
            0
        );
        assert!(
            self.wait().await.success(),
            "{}",
            fs::read_to_string(&self.log).unwrap()
        );
    }

    pub async fn request(&self, method: Method, path: &str, body: String, code: u16) -> Value {
        let (status, value) = self.response(method, path, body).await;
        assert_eq!(status, code, "{path}: {value}");
        value
    }

    pub async fn response(&self, method: Method, path: &str, body: String) -> (u16, Value) {
        let resp = self
            .http
            .request(method, format!("{}{path}", self.origin))
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap();
        let status = resp.status();
        let bytes = resp.bytes().await.unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            panic!("{path}: {status}: {e}: {}", String::from_utf8_lossy(&bytes))
        });
        (status.as_u16(), value)
    }

    pub async fn get(&self, path: &str) -> Value {
        self.request(Method::GET, path, String::new(), 200).await
    }

    pub async fn post(&self, path: &str, body: &Value, code: u16) -> Value {
        self.request(Method::POST, path, body.to_string(), code)
            .await
    }

    pub async fn poll(&self, path: &str, ready: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + WAIT;
        loop {
            let value = self.get(path).await;
            if ready(&value) {
                return value;
            }
            assert!(
                Instant::now() < end,
                "timeout at {path}: {value}\n{}\n{}",
                fs::read_to_string(&self.log).unwrap_or_default(),
                fs::read_to_string(self.log.with_file_name("peer-error")).unwrap_or_default()
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    pub async fn plan(&self, text: &str) -> Value {
        let request = json!({"request_id":id(), "text":text});
        self.post("/v1/plan/turns", &request, 202).await;
        let snapshot = self
            .poll("/v1/plan", |s| {
                s["turns"].as_array().unwrap().iter().any(|t| {
                    t["request_id"] == request["request_id"]
                        && matches!(t["status"].as_str(), Some("completed" | "failed"))
                })
            })
            .await;
        snapshot["turns"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["request_id"] == request["request_id"])
            .unwrap()
            .clone()
    }
}

pub const MISSION: &str = "/v1/missions/00000003-1111-4111-8111-111111111111";
pub const EXPLORATION: &str = "20000001-1111-4111-8111-111111111111";

impl Case {
    pub fn seed_mission(&self) -> Value {
        self.seed(false)
    }

    pub fn seed_with_checkouts(&self, failed: bool) -> Value {
        self.repositories();
        let mut mission = self.seed(failed);
        let database = self.database();
        let mut updates = Vec::new();
        for member in mission["projects"].as_array_mut().unwrap() {
            let path = self.0.join(member["name"].as_str().unwrap());
            let commit = git(&path, &["rev-parse", "refs/heads/main"]);
            member["base_commit"] = json!(commit);
            updates.push((
                member.to_string(),
                member["project_id"].as_str().unwrap().to_owned(),
            ));
        }
        // Keep fixture seeding synchronous, including inside Tokio tests.
        std::thread::spawn(move || {
            use reylo::sqlx::{
                self,
                sqlite::{SqliteConnectOptions, SqlitePoolOptions},
            };
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    let db = SqlitePoolOptions::new()
                        .max_connections(1)
                        .connect_with(
                            SqliteConnectOptions::new()
                                .filename(database)
                                .create_if_missing(true),
                        )
                        .await
                        .unwrap();
                    for (project_json, project_id) in updates {
                        sqlx::query("UPDATE mission_members SET project_json=? WHERE project_id=?")
                            .bind(project_json)
                            .bind(project_id)
                            .execute(&db)
                            .await
                            .unwrap();
                    }
                    db.close().await;
                });
        })
        .join()
        .unwrap();
        mission
    }

    pub fn seed(&self, failed: bool) -> Value {
        let database = self.database();
        let mut m = fixture("mission/mission");
        let p = fixture("mission/proposal");
        let pid = p["proposal_id"].as_str().unwrap().to_owned();
        let origin = p["origin_request_id"].as_str().unwrap().to_owned();
        let mid = m["mission_id"].as_str().unwrap().to_owned();
        let profile_id = id();
        let conversation_id = m["conversation_id"].as_str().map(str::to_owned);
        let brief_json = m["brief"].to_string();
        let selection_json = m["leader_selection"].to_string();
        let profile_config = m["leader_selection"]["configuration"].to_string();
        let proposal_json = p.to_string();
        let attempt_id = m["leader_attempt"]["attempt_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let projects: Vec<_> = m["projects"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(n, project)| {
                let key = project["project_id"].as_str().unwrap().to_owned();
                let name = project["name"].as_str().unwrap().to_owned();
                let root = self.0.join(&name);
                let root_str = root.to_str().map(str::to_owned);
                let common_dir = root.join(".git").to_str().map(str::to_owned);
                let base_commit = project["base_commit"].as_str().map(str::to_owned);
                let project_json = project.to_string();
                (
                    n as i64,
                    key,
                    name,
                    root_str,
                    common_dir,
                    base_commit,
                    project_json,
                )
            })
            .collect();
        // These fixtures seed synchronously, including inside Tokio tests.
        std::thread::spawn(move || {
            use reylo::sqlx::{
                self,
                sqlite::{SqliteConnectOptions, SqlitePoolOptions},
            };
            const MIGRATIONS: reylo::migrate::Migrator = reylo::migrate!();
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    let db = SqlitePoolOptions::new()
                        .max_connections(1)
                        .connect_with(
                            SqliteConnectOptions::new()
                                .filename(database)
                                .create_if_missing(true)
                                .foreign_keys(true),
                        )
                        .await
                        .unwrap();
                    MIGRATIONS.run(&db).await.unwrap();
                    sqlx::query(
                        "INSERT INTO plan_turns(request_id,status,user_text,assistant_text)
                                VALUES(?,'completed','Legacy question','Legacy findings')",
                    )
                    .bind(&origin)
                    .execute(&db)
                    .await
                    .unwrap();
                    sqlx::query("INSERT INTO mission_preparations VALUES(?,'done')")
                        .bind(&origin)
                        .execute(&db)
                        .await
                        .unwrap();
                    sqlx::query(
                        "INSERT INTO explorations(exploration_id,request_id,status,findings_text)
                                VALUES(?,?,'completed','Legacy findings')",
                    )
                    .bind(EXPLORATION)
                    .bind(&origin)
                    .execute(&db)
                    .await
                    .unwrap();
                    sqlx::query(
                        "INSERT INTO agents_profiles(profile_id,name,configuration) VALUES(?,'Legacy profile',?)",
                    )
                    .bind(&profile_id)
                    .bind(&profile_config)
                    .execute(&db)
                    .await
                    .unwrap();
                    sqlx::query(
                        "INSERT INTO mission_proposals(proposal_id,origin_id,current_revision) VALUES(?,?,1)",
                    )
                    .bind(&pid)
                    .bind(&origin)
                    .execute(&db)
                    .await
                    .unwrap();
                    sqlx::query("INSERT INTO mission_revisions VALUES(?,1,?,'[]')")
                        .bind(&pid)
                        .bind(&proposal_json)
                        .execute(&db)
                        .await
                        .unwrap();
                    sqlx::query(
                        "INSERT INTO mission_approvals(mission_id,proposal_id,revision,conversation_id,brief_json,selection_json)
                                VALUES(?,?,1,?,?,?)",
                    )
                    .bind(&mid)
                    .bind(&pid)
                    .bind(&conversation_id)
                    .bind(&brief_json)
                    .bind(&selection_json)
                    .execute(&db)
                    .await
                    .unwrap();
                    for (n, key, name, root_str, common_dir, base_commit, project_json) in projects {
                        sqlx::query("INSERT INTO projects VALUES(?,?,?,?)")
                            .bind(&key)
                            .bind(&name)
                            .bind(&root_str)
                            .bind(&common_dir)
                            .execute(&db)
                            .await
                            .unwrap();
                        sqlx::query("INSERT INTO exploration_projects VALUES(?,?,?,?)")
                            .bind(EXPLORATION)
                            .bind(&key)
                            .bind(&name)
                            .bind(&base_commit)
                            .execute(&db)
                            .await
                            .unwrap();
                        sqlx::query("INSERT INTO mission_members VALUES(?,?,?,?)")
                            .bind(&mid)
                            .bind(n)
                            .bind(&key)
                            .bind(&project_json)
                            .execute(&db)
                            .await
                            .unwrap();
                    }
                    sqlx::query(
                        "INSERT INTO mission_attempts(attempt_id,mission_id,state,reply)
                                VALUES(?,?,'completed','Legacy Leader reply')",
                    )
                    .bind(&attempt_id)
                    .bind(&mid)
                    .execute(&db)
                    .await
                    .unwrap();
                    if failed {
                        sqlx::query(
                            "UPDATE mission_attempts SET state='failed',reply='',error_code='harness_unavailable'",
                        )
                        .execute(&db)
                        .await
                        .unwrap();
                    }
                    db.close().await;
                });
        })
        .join()
        .unwrap();
        if failed {
            return fixture("mission/leader-failed");
        }
        m["leader_attempt"]["status"] = json!("completed");
        m["leader_attempt"]["assistant_text"] = json!("Legacy Leader reply");
        m
    }

    pub fn messages(&self, text: &str) -> Vec<Value> {
        let current = format!("Current user message (JSON string): {}", json!(text));
        self.prompts()
            .into_iter()
            .filter(|p| p["params"]["prompt"][2]["text"] == current)
            .collect()
    }
}

pub fn turn(text: &str) -> Value {
    let mut q = fixture("specify/submit");
    q["text"] = json!(text);
    q["request_id"] = json!(id());
    q
}

pub fn live(pid: i64) -> bool {
    assert!(pid > 1);
    Path::new("/proc").join(pid.to_string()).exists()
}

fn executable(name: &str) -> PathBuf {
    env::split_paths(&env::var_os("PATH").unwrap())
        .filter(|p| p.is_absolute())
        .map(|p| p.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("missing {name}"))
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new(executable("git"))
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
}

impl Case {
    pub fn repositories(&self) {
        for name in ["API", "Desktop"] {
            let root = self.0.join(name);
            fs::create_dir(&root).unwrap();
            git(&root, &["init", "-q", "--initial-branch=main"]);
            fs::write(root.join("source.txt"), name).unwrap();
            git(&root, &["add", "source.txt"]);
            git(&root, &["commit", "-q", "-m", name]);
            fs::write(root.join("source.txt"), "uncommitted").unwrap();
            fs::write(root.join("notes.txt"), "private notes").unwrap();
        }
    }

    pub fn hold(&self, name: &str) {
        fs::write(self.0.join(format!("hold-{name}")), "").unwrap();
    }

    pub async fn reached(&self, name: &str) {
        until(|| self.0.join(format!("reached-{name}")).exists(), name).await;
    }

    pub fn release(&self, name: &str) {
        fs::remove_file(self.0.join(format!("hold-{name}"))).unwrap();
    }

    pub fn worktrees(&self) -> PathBuf {
        self.0
            .join("data/missions")
            .join(MISSION.rsplit('/').next().unwrap())
            .join("worktrees")
    }
}

pub fn exact_selection() -> Value {
    let mut selection = fixture("mission/approve")["leader_selection"].clone();
    selection["configuration"]["model"] = json!("large");
    selection["configuration"]["options"] = json!({"reasoning_effort":"high"});
    selection
}
