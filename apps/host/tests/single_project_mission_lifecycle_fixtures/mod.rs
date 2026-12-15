//! Test-only Host process, closed executable search path and disposable Git plumbing.
use crate::support::{Case, git, id, until};
use reqwest::{Client, Method};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(45);
const DATE: &str = "2025-01-01T00:00:00Z";

fn provision(case: &Case) {
    // Real Git for every Host operation. Barriers live only in the ACP peers;
    // the Git boundary shim from Case::new is unnecessary in this scenario.
    fs::set_permissions(&case.0, fs::Permissions::from_mode(0o700)).unwrap();
    fs::rename(case.0.join("real-git"), case.0.join("git")).unwrap();
    for label in ["items", "verify-1", "rework", "total", "verify-2"] {
        case.hold(label);
    }
    let root = case.0.join("data/harnesses");
    let agent = root.join("mistral-vibe");
    let op = id();
    let version = agent.join("versions").join(&op);
    let relative = ".venv/bin/vibe-acp";
    fs::create_dir_all(version.join(".venv/bin")).unwrap();
    let python = fs::read_link(case.0.join("python3")).unwrap();
    let peer = format!("#!{}\n{}", python.display(), include_str!("peer.py"));
    for path in [case.0.join("leader"), version.join(relative)] {
        fs::write(&path, &peer).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let active = json!({"op":op,"relative":relative,"version":"3.2.1",
        "integrity":"fixture","sha256":format!("{:x}",Sha256::digest(peer.as_bytes())),
        "npm_tree":null});
    fs::write(agent.join("active.json"), active.to_string()).unwrap();
    let installed = json!({
        "latest":{"mistral-vibe":op},
        "by_id":{(op.as_str()):{"agent_id":"mistral-vibe","requested_version":"3.2.1",
            "request_id":op,"active_version":"3.2.1","state":"installed","error_code":null}}
    });
    fs::write(root.join("operations.json"), installed.to_string()).unwrap();
}

pub struct Host {
    child: Child,
    http: Client,
    origin: String,
    log: PathBuf,
    wait: Duration,
    pub case: Case,
}

fn tail(path: &Path) -> String {
    let bytes = fs::read(path).unwrap_or_default();
    String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(2048)..]).into_owned()
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if std::thread::panicking() {
            eprintln!(
                "Host: {}\nACP: {}",
                tail(&self.log),
                tail(&self.case.0.join("calls"))
            );
        }
        // Case::drop owns the complete repository, worktrees and data root.
    }
}

impl Host {
    pub async fn start(case: Case, mode: &str) -> Self {
        provision(&case);
        let log = case.0.join("host.ndjson");
        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_sakti-host"));
        command
            .env_clear()
            .env("HOME", &case.0)
            .env("PATH", &case.0)
            .env("TOKIO_WORKER_THREADS", "2")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("SAKTI_HOST_ADDR", "127.0.0.1:0")
            .env("SAKTI_HOST_DATA_DIR", case.0.join("data"))
            .env("SAKTI_VIBE_ACP_BIN", case.0.join("leader"))
            .current_dir(&case.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(fs::File::create(&log).unwrap());
        if mode.starts_with("check") {
            let path = std::env::var_os("PATH").unwrap();
            command.env(
                "PATH",
                std::env::join_paths(
                    std::iter::once(case.0.clone()).chain(std::env::split_paths(&path)),
                )
                .unwrap(),
            );
        }
        if mode.starts_with("check-live") {
            let source = std::env::var_os("SAKTI_LIVE_PI_INSTALL")
                .expect("set the managed Pi harness directory");
            let root = case.0.join("data/harnesses");
            assert!(
                Command::new("cp")
                    .args(["-a", "--"])
                    .arg(source)
                    .arg(root.join("pi"))
                    .status()
                    .unwrap()
                    .success()
            );
            command.env(
                "PI_CODING_AGENT_DIR",
                std::env::var_os("PI_CODING_AGENT_DIR").expect("set the configured Pi profile"),
            );
            for name in ["SSL_CERT_FILE", "SSL_CERT_DIR"] {
                if let Some(value) = std::env::var_os(name) {
                    command.env(name, value);
                }
            }
        }
        let child = command.spawn().unwrap();
        let mut host = Self {
            child,
            http,
            origin: String::new(),
            log,
            wait: if mode.starts_with("check-live") {
                Duration::from_secs(200)
            } else {
                WAIT
            },
            case,
        };
        until(
            || {
                assert!(host.child.try_wait().unwrap().is_none(), "Host exited");
                for line in fs::read_to_string(&host.log).unwrap().lines() {
                    if let Ok(v) = serde_json::from_str::<Value>(line)
                        && v["fields"]["event"] == "host_started"
                    {
                        let addr = v["fields"]["address"].as_str().unwrap();
                        assert!(addr.starts_with("127.0.0.1:"));
                        host.origin = format!("http://{addr}");
                        return true;
                    }
                }
                false
            },
            "Host startup",
        )
        .await;
        host
    }

    pub async fn stop(mut self) {
        // SAFETY: the test owns this unreaped child.
        assert_eq!(
            unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) },
            0
        );
        until(|| self.child.try_wait().unwrap().is_some(), "Host exit").await;
        assert!(self.child.wait().unwrap().success());
    }

    pub fn assert_check_reaped(&self) {
        let tasks = format!("/proc/{}/task", self.child.id());
        for task in fs::read_dir(tasks).unwrap().flatten() {
            let children = fs::read_to_string(task.path().join("children")).unwrap_or_default();
            for pid in children.split_whitespace() {
                let name = fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
                assert_ne!(name.trim(), "bwrap", "sandbox process {pid} remains");
            }
        }
    }

    pub async fn request(&self, method: Method, path: &str, req: &Value, code: u16) -> Value {
        let mut call = self.http.request(method, format!("{}{path}", self.origin));
        if !req.is_null() {
            call = call
                .header("Content-Type", "application/json")
                .body(req.to_string());
        }
        let response = call.send().await.unwrap_or_else(|e| panic!("{path}: {e}"));
        let status = response.status().as_u16();
        let body = response.text().await.unwrap();
        assert_eq!(status, code, "{path}: {body:.2048}");
        serde_json::from_str(&body).unwrap_or_else(|e| panic!("{path}: {e}: {body:.2048}"))
    }

    pub async fn get(&self, path: &str) -> Value {
        self.request(Method::GET, path, &Value::Null, 200).await
    }

    pub async fn post(&self, path: &str, body: &Value, code: u16) -> Value {
        self.request(Method::POST, path, body, code).await
    }

    pub async fn poll(&self, path: &str, ready: impl Fn(&Value) -> bool) -> Value {
        let until = Instant::now() + self.wait;
        loop {
            let state = self.get(path).await;
            if ready(&state) {
                return state;
            }
            assert!(
                Instant::now() < until && !self.case.0.join("peer-failed").exists(),
                "no progress at {path}: {:.2048}",
                state.to_string()
            );
            tokio::time::sleep(Duration::from_millis(75)).await;
        }
    }

    pub fn assert_calls(&self, review: &Value) {
        let calls = fs::read_to_string(self.case.0.join("calls")).unwrap();
        assert_eq!(
            calls.lines().collect::<Vec<_>>(),
            [
                "plan", "proposal", "specify", "graph", "items", "verify-1", "rework", "total",
                "verify-2", "repair"
            ]
        );
        let events = self.case.events();
        let last = events.last().unwrap();
        assert_eq!(last["label"], "repair");
        assert_eq!(&last["review"], review);
    }
}

pub fn head(dir: &Path) -> String {
    git(dir, &["rev-parse", "HEAD"])
}

fn local(repo: &Path, args: &[&str], expected: i32) -> String {
    let root = repo.parent().unwrap();
    let out = Command::new(root.join("git"))
        .env_clear()
        .env("PATH", root)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_AUTHOR_DATE", DATE)
        .env("GIT_COMMITTER_DATE", DATE)
        .current_dir(repo)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(expected),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
}

pub fn commit(repo: &Path, text: &str, message: &str) -> String {
    fs::write(repo.join("response.json"), text).unwrap();
    git(repo, &["add", "--", "response.json"]);
    local(repo, &["commit", "-qm", message], 0);
    head(repo)
}

pub fn repair_candidate(repo: &Path, target: &str, reviewed: &str) -> String {
    let conflict = local(
        repo,
        &[
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            "-z",
            target,
            reviewed,
        ],
        1,
    );
    let (_, paths) = conflict.split_once('\0').unwrap();
    assert_eq!(paths, "response.json\0");
    let tree = git(repo, &["rev-parse", &format!("{reviewed}^{{tree}}")]);
    let candidate = local(
        repo,
        &[
            "commit-tree",
            &tree,
            "-p",
            target,
            "-p",
            reviewed,
            "-m",
            "Equivalent JSON",
        ],
        0,
    );
    assert_eq!(head(repo), target);
    candidate
}
