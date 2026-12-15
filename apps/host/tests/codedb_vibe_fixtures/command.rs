//! Exercise the production command binary against separate controlled
//! provider and scanner peers. No ACP privileges or real credentials.
use super::{Case, vibe_codedb_command as grant};
use serde_json::{Value, json};
use std::{
    env, fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    time::{sleep, timeout},
};
use uuid::Uuid;

fn launch(f: &Case) -> (Command, PathBuf) {
    let home = f
        .data
        .join("harnesses/worker-homes")
        .join(Uuid::new_v4().to_string());
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&home)
        .unwrap();
    let path = env::var_os("PATH").unwrap();
    let python = env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("python3"))
        .find(|file| file.is_file())
        .unwrap();
    let mut cmd = Command::new(python);
    cmd.args(["-I", "-c", include_str!("command_peer.py")])
        .current_dir(&f.a)
        .env_clear()
        .env("PATH", path)
        .env("VIBE_ENABLE_MCP", "false")
        .env("VIBE_HOME", &home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .process_group(0);
    (cmd, home)
}

struct Worker {
    bin: PathBuf,
    operation: String,
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Worker {
    async fn start(f: &Case) -> (Self, grant::CommandGrant) {
        let (mut cmd, home) = launch(f);
        let operation = Uuid::new_v4().to_string();
        let grant = grant::prepare(&mut cmd, &home, &f.data, &f.a, &operation, false)
            .await
            .unwrap();
        assert!(grant.guidance().contains("sakti-tool call codedb_context"));
        let mut child = cmd.spawn().unwrap();
        let worker = Self {
            bin: home.join("sakti-codedb"),
            operation,
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
        };
        (worker, grant)
    }

    async fn send(&mut self, v: Value) {
        self.input
            .write_all(format!("{v}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn recv(&mut self) -> Value {
        let mut line = String::new();
        timeout(Duration::from_secs(26), self.output.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        serde_json::from_str(&line).expect("controlled provider reply")
    }

    async fn ask(&mut self, v: Value) -> Value {
        self.send(v).await;
        self.recv().await
    }

    async fn finish(mut self) {
        drop(self.input);
        assert!(self.child.wait().await.unwrap().success());
    }
}

fn search(query: &str) -> Value {
    json!({"argv":["call","codedb_search",json!({"query":query}).to_string()]})
}

fn success(reply: Value, found: &str) {
    assert_eq!(reply["code"], 0, "{reply}");
    let result = &reply["result"];
    assert_eq!(result["isError"], false);
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.contains(found));
    assert!(result.get("_meta").is_none());
    assert!(!result.to_string().contains("PRIVATE_SENTINEL"));
}

fn scanner(f: &Case) -> String {
    let mut pids = fs::read_dir(f.data.join("tools/codedb"))
        .unwrap()
        .flatten()
        .filter_map(|e| fs::read_to_string(e.path().join("home/scanner-pid")).ok());
    let pid = pids.next().unwrap();
    assert!(pids.next().is_none());
    pid
}

fn records(path: &Path, operation: &str) -> Vec<Value> {
    let log = fs::read_to_string(path).unwrap();
    for private in [
        "mark_alpha",
        "mark_fresh",
        "DUMMY_TEST_KEY",
        "PRIVATE_SENTINEL",
    ] {
        assert!(!log.contains(private));
    }
    log.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["fields"].take())
        .filter(|v| v["event"] == "worker_codedb_call" && v["operation_id"] == operation)
        .collect()
}

#[tokio::test]
async fn codedb_vibe_grant_is_lazy_scoped_warm_and_revocable() {
    let f = Case::new();
    let log = f.data.join("events.ndjson");
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_writer(Mutex::new(fs::File::create(&log).unwrap()))
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);
    let _peer = grant::fixture::arm(&f.data, &f.a, &f.pin);
    let (mut w, grant) = Worker::start(&f).await;
    assert_eq!(w.ask(search("mark_alpha")).await["code"], 1);
    grant.arm();
    grant.arm();
    let mut foreign = search("mark_beta");
    foreign["cwd"] = json!(f.b);
    for request in [
        foreign,
        json!({"argv":["call","codedb_status","{\"project\":\"elsewhere\"}"]}),
        json!({"argv":["call","codedb_read","{\"path\":\"../main.rs\"}"]}),
        json!({"argv":["call","codedb_context","{\"task\":\"test\",\"semantic\":\"hybrid\"}"]}),
        json!({"argv":["call","codedb_status","-"],"stdin":" ".repeat(16385)}),
        json!({"argv":["call","codedb_status","[]"]}),
        json!({"argv":["call","codedb_status","{}","--token"]}),
    ] {
        let reply = w.ask(request).await;
        assert_eq!(reply["code"], 1);
        assert!(reply["result"].is_null());
    }
    assert!(!f.data.join("tools/codedb").exists());
    assert!(records(&log, &w.operation).is_empty());

    let first = w
        .ask(json!({"argv":["call","codedb_context","-"],"stdin":"{\"task\":\"find mark_alpha\"}"}))
        .await;
    success(first, "fn mark_alpha");
    let old = scanner(&f);
    success(w.ask(search("mark_beta")).await, "no matches");
    assert_eq!(old, scanner(&f));
    fs::write(f.a.join("main.rs"), "fn mark_fresh() {}\n").unwrap();
    success(w.ask(search("mark_fresh")).await, "fn mark_fresh");
    assert_ne!(old, scanner(&f));
    assert!(!Path::new("/proc").join(old).exists());
    let denied = w
        .ask(json!({"argv":["call","codedb_read","{\"path\":\"outside.rs\"}"]}))
        .await;
    assert_eq!(denied["code"], 1);
    assert_eq!(denied["result"]["isError"], true);
    assert!(denied.to_string().contains("codedb_path_denied"));

    w.send(search("block")).await;
    let (home, pid) = f.blocked().await;
    timeout(Duration::from_secs(2), async {
        while !records(&log, &w.operation)
            .iter()
            .any(|e| e["call_id"] == 5 && e["phase"] == "dispatched")
        {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    grant.close().await;
    let interrupted = w.recv().await;
    assert_eq!(interrupted["code"], 1);
    assert!(interrupted["result"].is_null());
    assert!(!w.bin.exists());
    assert!(!home.exists());
    assert!(!Path::new("/proc").join(pid).exists());
    assert_eq!(w.ask(search("mark_fresh")).await["missing"], true);

    let events = records(&log, &w.operation);
    assert_eq!(events.len(), 14);
    assert_eq!(events[0]["phase"], "accepted");
    assert_eq!(events[0]["tool"], "codedb_context");
    assert_eq!(events[1]["phase"], "dispatched");
    assert_eq!(events[2]["phase"], "completed");
    assert_eq!(events[2]["outcome"], "ok");
    assert_eq!(events[2]["dispatched"], true);
    assert_eq!(events[10]["outcome"], "tool_error");
    assert_eq!(events[10]["dispatched"], false);
    assert_eq!(events[13]["outcome"], "cancelled");
    assert_eq!(events[13]["dispatched"], true);

    // Rebinding the checkout doesn't admit a caller from the old group.
    let (mut resumed, next) = Worker::start(&f).await;
    next.arm();
    let mut stale = search("mark_fresh");
    stale["other_bin"] = json!(resumed.bin);
    assert_eq!(w.ask(stale).await["code"], 1);
    success(resumed.ask(search("mark_fresh")).await, "fn mark_fresh");
    let pid = scanner(&f);
    drop(next);
    assert!(!resumed.bin.exists());
    timeout(Duration::from_secs(3), async {
        while Path::new("/proc").join(&pid).exists() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    w.finish().await;
    resumed.finish().await;
}

#[tokio::test]
async fn codedb_vibe_unavailable_preserves_launch_and_cold_errors_are_not_success() {
    let f = Case::new();
    let (mut cmd, home) = launch(&f);
    let environment = |cmd: &Command| {
        cmd.as_std()
            .get_envs()
            .map(|(k, v)| (k.to_owned(), v.map(ToOwned::to_owned)))
            .collect::<Vec<_>>()
    };
    let before = environment(&cmd);
    let op = Uuid::new_v4().to_string();
    assert!(
        grant::prepare(&mut cmd, &home, &f.data, &f.a, &op, false)
            .await
            .is_none()
    );
    assert!(!home.join("sakti-codedb").exists());
    assert_eq!(before, environment(&cmd));
    let _peer = grant::fixture::arm(&f.data, &f.a, &f.pin);
    let (mut w, unarmed) = Worker::start(&f).await;
    drop(unarmed);
    assert_eq!(w.ask(search("mark_alpha")).await["missing"], true);
    assert!(!w.bin.exists());
    w.finish().await;
    fs::write(f.a.join("index_failure.rs"), "fn fail() {}").unwrap();
    let (mut w, grant) = Worker::start(&f).await;
    grant.arm();
    let failed = w.ask(search("mark_alpha")).await;
    assert_eq!(failed["code"], 1);
    assert_eq!(failed["result"]["isError"], true);
    assert!(failed.to_string().contains("codedb_unavailable"));
    assert!(!failed.to_string().contains("PRIVATE_SENTINEL"));
    grant.close().await;
    w.finish().await;
}

#[tokio::test]
#[ignore = "requires a verified Linux CodeDB pin; run this test alone"]
async fn codedb_vibe_real_scoped_broker() {
    let f = Case::new();
    fs::copy(env::var_os("SAKTI_TEST_CODEDB").unwrap(), &f.pin).unwrap();
    fs::set_permissions(&f.pin, fs::Permissions::from_mode(0o700)).unwrap();
    // SAFETY: this single-test invocation owns its private provider group,
    // matching the subreaper contract of the production Tree.
    assert_eq!(
        unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) },
        0
    );
    let (mut w, grant) = Worker::start(&f).await;
    let group = w.child.id().unwrap() as i32;
    grant.arm();
    success(w.ask(search("mark_alpha")).await, "mark_alpha");
    success(w.ask(search("mark_alpha")).await, "mark_alpha");
    fs::write(f.a.join("main.rs"), "fn mark_fresh() {}\n").unwrap();
    success(w.ask(search("mark_fresh")).await, "mark_fresh");
    grant.close().await;
    w.finish().await;
    timeout(Duration::from_secs(3), async {
        loop {
            // SAFETY: only adopted children in the fixture's group.
            let pid = unsafe { libc::waitpid(-group, std::ptr::null_mut(), libc::WNOHANG) };
            if pid > 0 {
                break;
            }
            assert_eq!(pid, 0);
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    // SAFETY: test-only identity probe; never send a signal.
    assert_eq!(unsafe { libc::kill(-group, 0) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
}
