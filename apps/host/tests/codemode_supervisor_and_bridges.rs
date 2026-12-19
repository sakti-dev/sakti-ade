//! Credential-free Wave 2 contract. Build the real helper before running this target.
#![allow(
    dead_code,
    unused_imports,
    reason = "Integration target mounts the production Host modules"
)]
#[path = "../src/agents/mod.rs"]
mod agents;
#[path = "../src/missions/build/mod.rs"]
mod builds;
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
use builds::db;
use harnesses::catalog;
use harnesses::toolkits::{
    codemode::{CodemodeRegistry, roles::CodemodeRole, supervisor::*},
    workspace::paths::{PathPolicy, ProjectMount},
};
use sakti_protocol::{CodemodeScriptStatus as Status, ToolActivity, ToolStatus};
use serde_json::{Value, json};
use std::{
    fs,
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{Semaphore, mpsc, watch},
    time::{sleep, timeout},
};
static PROCESSES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
fn helper() -> PathBuf {
    if let Some(bin) = std::env::var_os("SAKTI_CODEMODE_HELPER_BIN") {
        return PathBuf::from(bin)
            .canonicalize()
            .expect("invalid SAKTI_CODEMODE_HELPER_BIN");
    }
    let exe = std::env::current_exe().unwrap();
    let candidates = [
        exe.parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("sakti-codemode-helper"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/sakti-codemode-helper"),
    ];
    candidates
        .into_iter()
        .find_map(|p| p.canonicalize().ok())
        .expect("build sakti-codemode-helper first (or set SAKTI_CODEMODE_HELPER_BIN)")
}
#[derive(Default)]
struct Events(Mutex<Vec<String>>);
impl SupervisorEvents for Events {
    fn on_script_updated(&self, s: sakti_protocol::CodemodeScriptSummary) {
        self.0
            .lock()
            .unwrap()
            .push(format!("{}:{}", s.script_id, s.status.as_str()));
    }
    fn on_tool_started(&self, t: ToolActivity) {
        self.0.lock().unwrap().push(format!("start:{}", t.ordinal));
    }
    fn on_tool_finished(&self, t: ToolActivity) {
        self.0.lock().unwrap().push(format!("end:{}", t.ordinal));
    }
}
struct Host {
    dir: tempfile::TempDir,
    root: PathBuf,
    ctx: RunContext,
    sup: Supervisor,
    events: Arc<Events>,
}
impl Host {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("host");
        let project = dir.path().join("project");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&project).unwrap();
        let git = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&project)
            .status()
            .unwrap();
        assert!(git.success());
        fs::write(project.join("note"), "cold mountain\n").unwrap();
        let c = db::open(root.join("host.sqlite3"), db::Policy::ServiceStartup).unwrap();
        db::activity::install(&c).unwrap();
        db::codemode::install(&c).unwrap();
        drop(c);
        let policy = Arc::new(PathPolicy {
            role: CodemodeRole::BuildWorker,
            host_data_dir: root.clone(),
            home_dir: None,
            projects: vec![ProjectMount {
                project_id: "p".into(),
                name: "test".into(),
                worktree_root: project,
                pinned_commit: None,
            }],
            other_registered_project_roots: vec![],
            allowed_external_roots: None,
        });
        let events = Arc::new(Events::default());
        let ctx = RunContext {
            scope: db::activity::Scope::Worker,
            conversation_id: "c".into(),
            turn_id: "t".into(),
            policy,
            registry: Arc::default(),
            events: events.clone(),
            domain: None,
            index: None,
        };
        let sup = Supervisor::with_helper_bin(&root, &helper()).unwrap();
        Self {
            dir,
            root,
            ctx,
            sup,
            events,
        }
    }
    fn conn(&self) -> rusqlite::Connection {
        db::open(self.root.join("host.sqlite3"), db::Policy::Observation).unwrap()
    }
    async fn run(&self, code: &str) -> SupervisorOutcome {
        let (_keep, rx) = watch::channel(false);
        self.sup
            .execute(self.ctx.clone(), json!({"code":code}), rx)
            .await
            .unwrap()
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_vm_workspace_store_activity_and_overflow_http() {
    let _serial = PROCESSES.lock().await;
    let h = Host::new();
    let first=h.run(r#"const [file,hits]=await Promise.all([tools.read({path:"note"}), tools.grep({pattern:"mountain",path:"."})]);
text(file.content); text(hits.total_shown); text(await api("git")); console.log("logged"); store("k",{v:1}); return "end";"#).await;
    assert_eq!(first.status, Status::Completed, "{}", first.model_text);
    for word in ["cold mountain", "git_", "logged", "<console_output>", "end"] {
        assert!(first.model_text.contains(word), "{word}");
    }
    let activity = db::activity::read(&h.conn(), h.ctx.scope, &h.ctx.turn_id, true)
        .unwrap()
        .unwrap();
    assert_eq!(activity.scripts[0].status, Status::Completed);
    assert_eq!(activity.calls.len(), 2);
    for c in &activity.calls {
        assert_eq!(
            c.parent_script_id.as_deref(),
            Some(first.script_id.as_str())
        );
        assert!(c.duration_ms.is_some());
        assert_eq!(c.status, ToolStatus::Completed);
    }
    let names = h.events.0.lock().unwrap().clone();
    for id in [1, 2] {
        assert!(names.contains(&format!("start:{id}")));
        assert!(names.contains(&format!("end:{id}")));
    }
    assert_eq!(
        names.last(),
        Some(&format!("{}:completed", first.script_id))
    );
    assert!(
        h.run("return load('k').v === 1 ? 'stored' : 'missing';")
            .await
            .model_text
            .contains("stored")
    );
    let bad = h
        .run("store('bad',1);\n// preserve line number\nthrow new Error('intentional');")
        .await;
    assert_eq!(bad.status, Status::Failed);
    assert_eq!(
        h.conn()
            .query_row(
                "SELECT error_line FROM codemode_runs WHERE script_id=?1 AND status='failed'",
                [&bad.script_id],
                |r| r.get::<_, u32>(0)
            )
            .unwrap(),
        3
    );
    assert!(
        h.run("return typeof load('bad') === 'undefined' ? 'rolled back' : 'wrong';")
            .await
            .model_text
            .contains("rolled back")
    );
    let full = h.run("text('A'.repeat(52000)); return 'TAIL';").await;
    let id = full.overflow_artifact_id.as_ref().unwrap();
    assert!(
        full.truncated
            && full.model_text.contains(&format!("artifact_id={id}"))
            && full.model_text.contains("TAIL")
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!(
        "http://{}/v1/codemode/artifacts/",
        listener.local_addr().unwrap()
    );
    let app = harnesses::router(harnesses::open(&h.root).unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let reply = reqwest::get(format!("{base}{id}?offset=0&limit=1024"))
        .await
        .unwrap();
    assert_eq!(reply.status(), 200);
    assert_eq!(reply.headers()["cache-control"], "no-store");
    let body: sakti_protocol::CodemodeOverflowSlice =
        serde_json::from_slice(&reply.bytes().await.unwrap()).unwrap();
    assert_eq!(body.returned_bytes, 1024);
    assert!(body.total_bytes > 52_000 && body.truncated);
    assert_eq!(body.content, full.model_text[..1024]);
    for (suffix, status) in [
        ("missing", 404),
        ("invalid!", 400),
        ("missing?limit=-1", 400),
    ] {
        let reply = reqwest::get(format!("{base}{suffix}")).await.unwrap();
        assert_eq!(reply.status().as_u16(), status);
        assert_eq!(reply.headers()["cache-control"], "no-store");
    }
    server.abort();
}
struct Block {
    seen: mpsc::UnboundedSender<String>,
    gate: Arc<Semaphore>,
}
impl DomainDispatcher for Block {
    fn names(&self, _: CodemodeRole) -> Vec<String> {
        vec!["barrier".into()]
    }
    fn dispatch<'a>(
        &'a self,
        _: CodemodeRole,
        _: &'a str,
        args: Value,
        _: watch::Receiver<bool>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(async move {
            self.seen.send(args["id"].as_str().unwrap().into()).unwrap();
            self.gate.acquire().await.unwrap().forget();
            Ok(json!("done"))
        })
    }
}
fn start(
    s: Supervisor,
    c: RunContext,
    code: String,
    timeout_ms: u64,
) -> (
    watch::Sender<bool>,
    tokio::task::JoinHandle<SupervisorOutcome>,
) {
    let (stop, rx) = watch::channel(false);
    (
        stop,
        tokio::spawn(async move {
            s.execute(c, json!({"code":code,"timeout_ms":timeout_ms}), rx)
                .await
                .unwrap()
        }),
    )
}
async fn await_file(path: &Path) -> String {
    timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(s) = fs::read_to_string(path)
                && !s.is_empty()
            {
                break s;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("fixture observation")
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_vm_fifo_domain_parallel_and_cancel() {
    let _serial = PROCESSES.lock().await;
    let mut h = Host::new();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let gate = Arc::new(Semaphore::new(0));
    h.ctx.domain = Some(Arc::new(Block {
        seen: tx,
        gate: gate.clone(),
    }));
    let mut running = vec![];
    for i in 0..4 {
        let id = i.to_string();
        let code = format!("return await tools.barrier({{id:'{id}'}});");
        running.push(start(h.sup.clone(), h.ctx.clone(), code, 60_000));
        assert_eq!(
            timeout(Duration::from_secs(15), rx.recv())
                .await
                .unwrap()
                .unwrap(),
            id
        );
    }
    let (_expired, queued) = start(
        h.sup.clone(),
        h.ctx.clone(),
        "return await tools.barrier({id:'expired'});".into(),
        1000,
    );
    assert_eq!(queued.await.unwrap().status, Status::TimedOut);
    assert!(rx.try_recv().is_err());
    // Admission is shared across separately constructed Supervisor handles.
    let other = Supervisor::with_helper_bin(&h.root, &helper()).unwrap();
    let (_keep, fifth) = start(
        other,
        h.ctx.clone(),
        "return await tools.barrier({id:'fifth'});".into(),
        60_000,
    );
    running[0].0.send_replace(true);
    assert_eq!(
        timeout(Duration::from_secs(15), rx.recv())
            .await
            .unwrap()
            .unwrap(),
        "fifth"
    );
    gate.add_permits(4);
    for (i, (_keep, job)) in running.into_iter().enumerate() {
        assert_eq!(
            job.await.unwrap().status,
            if i == 0 {
                Status::Aborted
            } else {
                Status::Completed
            }
        );
    }
    assert_eq!(fifth.await.unwrap().status, Status::Completed);
    let (_keep, job) = start(
        h.sup.clone(),
        h.ctx.clone(),
        "return await Promise.all([tools.barrier({id:'a'}),tools.barrier({id:'b'})]);".into(),
        60_000,
    );
    for _ in 0..2 {
        timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
    }
    gate.add_permits(2);
    let both = job.await.unwrap();
    let groups:Vec<(Option<String>,u64)>=h.conn().prepare("SELECT parallel_group,duration_ms FROM conversation_tool_calls WHERE parent_script_id=?1 ORDER BY ordinal").unwrap()
        .query_map([both.script_id],|r|Ok((r.get(0)?,r.get(1)?))).unwrap().collect::<Result<_,_>>().unwrap();
    assert_eq!(groups.len(), 2);
    assert!(groups[0].0.is_some());
    assert_eq!(groups[0].0, groups[1].0);
    let (_keep, tight) = start(h.sup.clone(), h.ctx.clone(), "while(true){}".into(), 1000);
    assert_eq!(
        timeout(Duration::from_secs(8), tight)
            .await
            .unwrap()
            .unwrap()
            .status,
        Status::TimedOut
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn finished_is_not_reap_and_dropped_callers_do_not_abandon_children() {
    let _serial = PROCESSES.lock().await;
    use std::os::unix::fs::PermissionsExt;
    let h = Host::new();
    let py = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join("python3"))
        .find(|p| p.is_file())
        .unwrap()
        .canonicalize()
        .unwrap();
    let fixture = h.dir.path().join("helper-fixture");
    let probe = h.dir.path().join("probe");
    fs::create_dir(&probe).unwrap();
    let script = r#"import json, os, sys, time
from pathlib import Path
probe = Path(PROBE)
frame = json.loads(sys.stdin.readline())
name = frame["code"]
assert name in ("held0","held1","held2","held3","first","second","expired","dropped","timeout")
assert not any(k.startswith("SAKTI_") or k in ("HOME","OPENAI_API_KEY") for k in os.environ)
if name == "second": assert (probe / "first").is_file(), "FIFO order changed"
tmp = probe / (name + ".tmp")
tmp.write_text(str(os.getpid()) + " " + str(frame["limits"]["timeout_ms"]))
tmp.rename(probe / name)
if name.startswith('held'):
    while not (probe / 'all-ready').exists(): time.sleep(.005)
if name in ("dropped","timeout"):
    time.sleep(60)
else:
    print(json.dumps({"type":"finished","status":"completed","items":[],"console":[],
        "duration_ms":1,"store_writes":None,"error":None}),flush=True)
    if name.startswith("held"):
        while not (probe / ("release-" + name)).exists(): time.sleep(.01)
"#
    .replace("PROBE", &json!(probe).to_string());
    fs::write(&fixture, format!("#!{}\n{}", py.display(), script)).unwrap();
    fs::set_permissions(&fixture, fs::Permissions::from_mode(0o700)).unwrap();
    let sup = Supervisor::with_helper_bin(&h.root, &fixture).unwrap();
    let mut jobs = Vec::new();
    for i in 0..4 {
        let name = format!("held{i}");
        jobs.push(start(sup.clone(), h.ctx.clone(), name, 60_000));
    }
    let mut pids = Vec::new();
    for i in 0..4 {
        pids.push(
            await_file(&probe.join(format!("held{i}")))
                .await
                .split_whitespace()
                .next()
                .unwrap()
                .to_owned(),
        );
    }
    fs::write(probe.join("all-ready"), "go").unwrap();
    // All four have issued Finished, but are still alive. Queue in definite order:
    // an initial receipt is committed after the corresponding semaphore waiter was polled.
    let (_keep, q1) = start(sup.clone(), h.ctx.clone(), "first".into(), 20_000);
    wait_running(&h, "first").await;
    let (_keep2, q2) = start(sup.clone(), h.ctx.clone(), "second".into(), 20_000);
    wait_running(&h, "second").await;
    let (_exp, expire) = start(sup.clone(), h.ctx.clone(), "expired".into(), 1000);
    assert_eq!(expire.await.unwrap().status, Status::TimedOut);
    assert!(!probe.join("expired").exists());
    assert!(!probe.join("first").exists() && !probe.join("second").exists());
    fs::write(probe.join("release-held0"), "ok").unwrap();
    let used = await_file(&probe.join("first")).await;
    assert!(
        used.split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u64>()
            .unwrap()
            < 19_200
    );
    assert!(
        !Path::new("/proc").join(&pids[0]).exists(),
        "slot released before direct child reap"
    );
    assert_eq!(q1.await.unwrap().status, Status::Completed);
    assert_eq!(q2.await.unwrap().status, Status::Completed);
    for i in 1..4 {
        fs::write(probe.join(format!("release-held{i}")), "ok").unwrap();
    }
    for (_keep, j) in jobs {
        assert_eq!(j.await.unwrap().status, Status::Completed);
    }
    for p in &pids {
        assert!(!Path::new("/proc").join(p).exists());
    }
    // Cancel by dropping the waiting application task; the owned run still settles.
    let (_keep, j) = start(sup.clone(), h.ctx.clone(), "dropped".into(), 60_000);
    let seen = await_file(&probe.join("dropped")).await;
    j.abort();
    let _ = j.await;
    wait_status(&h, "dropped", "aborted").await;
    assert!(
        !Path::new("/proc")
            .join(seen.split_whitespace().next().unwrap())
            .exists()
    );
    let (_keep, j) = start(sup, h.ctx.clone(), "timeout".into(), 1000);
    let seen = await_file(&probe.join("timeout")).await;
    assert_eq!(
        timeout(Duration::from_secs(8), j)
            .await
            .unwrap()
            .unwrap()
            .status,
        Status::TimedOut
    );
    assert!(
        !Path::new("/proc")
            .join(seen.split_whitespace().next().unwrap())
            .exists()
    );
}
async fn wait_status(h: &Host, code: &str, status: &str) {
    timeout(Duration::from_secs(10), async {
        loop {
            let got = h
                .conn()
                .query_row(
                    "SELECT count(*) FROM codemode_runs WHERE code=?1 AND status=?2",
                    [code, status],
                    |r| r.get::<_, u32>(0),
                )
                .unwrap();
            if got == 1 {
                break;
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
async fn wait_running(h: &Host, code: &str) {
    wait_status(h, code, "running").await;
}

#[test]
fn scoped_native_and_provider_bridges() {
    use CodemodeRole::*;
    use harnesses::providers::{
        codex::{
            self,
            client::{admit_codemode_item, verify_sakti_codemode_inventory},
        },
        native_tools::{CodexWebSearch, NativeToolsConfig},
        vibe,
    };
    let defaults = NativeToolsConfig::bundled().unwrap();
    for role in [Captain, LeaderSpecify, BuildWorker] {
        assert_eq!(
            defaults.effective_for_role(role).codex_web_search,
            CodexWebSearch::Live
        );
    }
    let config = |pi: Value, vibe: Value| {
        json!({"version":1,"codex":{"web_search":"live"},"pi":{"additive_extensions":pi},"mistral_vibe":{"additive_tools":vibe}}).to_string()
    };
    for name in [
        "bash",
        "edit",
        "read",
        "update_plan",
        "sakti_codemode",
        "read_file",
        "*",
        "re:.*",
        "../unsafe",
    ] {
        assert!(NativeToolsConfig::from_str(&config(json!([name]), json!([]))).is_err());
        assert!(NativeToolsConfig::from_str(&config(json!([]), json!([name]))).is_err());
    }
    let extra =
        NativeToolsConfig::from_str(&config(json!(["calendar"]), json!(["weather"]))).unwrap();
    for role in [Verify, SubagentExplore, SubagentGeneral] {
        let n = extra.effective_for_role(role);
        assert_eq!(n.codex_web_search, CodexWebSearch::Disabled);
        assert!(n.pi_additive_extensions.is_empty() && n.vibe_additive_tools.is_empty());
    }
    let native = extra.effective_for_role(Captain);
    let config = codex::codemode_config(
        Path::new("/host/private/catalog.json"),
        json!({"sakti":{"required":true}}),
        &native,
    );
    assert_eq!(config["model_catalog_json"], "/host/private/catalog.json");
    assert_eq!(config["web_search"], "live");
    assert_eq!(config["mcp_servers"]["sakti"]["required"], true);
    assert_eq!(config["agents"]["enabled"], false);
    for key in [
        "shell_tool",
        "view_image",
        "multi_agent",
        "multi_agent_v2",
        "hooks",
        "plugins",
        "apps",
        "goals",
        "code_mode",
    ] {
        assert_eq!(config["features"][key], false);
    }
    for key in ["update_plan", "experimental_request_user_input"] {
        assert_eq!(config["tools"][key]["enabled"], false);
    }
    let catalog =
        codex::strip_model_catalog(json!({"models":[{"supports_search_tool":true}]})).unwrap();
    let m = &catalog["models"][0];
    assert_eq!(m["supports_search_tool"], false);
    assert_eq!(m["multi_agent_version"], "disabled");
    assert_eq!(m["shell_type"], "disabled");
    assert!(m["apply_patch_tool_type"].is_null());
    assert_eq!(m["experimental_supported_tools"], json!([]));
    let inventory =
        |tools: Value| json!({"data":[{"name":"sakti","tools":tools}],"nextCursor":null});
    assert!(
        verify_sakti_codemode_inventory(&inventory(
            json!({"sakti_codemode":{"name":"sakti_codemode"}})
        ))
        .is_ok()
    );
    for tools in [
        json!({}),
        json!({"sakti_codemode":{},"read":{}}),
        json!({"sakti_codemode":{"name":"shell"}}),
    ] {
        assert!(verify_sakti_codemode_inventory(&inventory(tools)).is_err());
    }
    assert!(admit_codemode_item(
        &json!({"type":"mcpToolCall","server":"sakti","tool":"sakti_codemode"}),
        false
    ));
    for kind in [
        "commandExecution",
        "fileChange",
        "plan",
        "requestUserInput",
        "dynamicToolCall",
        "mcpToolCall",
    ] {
        assert!(!admit_codemode_item(
            &json!({"type":kind,"server":"other","tool":"read"}),
            true
        ));
    }
    for allow in [false, true] {
        assert_eq!(
            admit_codemode_item(&json!({"type":"webSearch"}), allow),
            allow
        );
    }
    let profile = |cfg: &_| {
        vibe::codemode_profile_toml(cfg)
            .unwrap()
            .parse::<toml_edit::DocumentMut>()
            .unwrap()
    };
    for (role, strict) in [(Verify, true), (Captain, false)] {
        let doc = profile(&extra.effective_for_role(role));
        for k in ["enable_mcp", "enable_connectors"] {
            assert_eq!(doc[k].as_bool(), Some(false));
        }
        let a = doc["enabled_tools"].as_array().unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(
            a.get(0).unwrap().as_str(),
            Some(if strict { "re:^$" } else { "weather" })
        );
        let d = doc["disabled_tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(d.contains(&"*"), strict);
        if !strict {
            for name in [
                "bash",
                "read_file",
                "write_file",
                "search_replace",
                "ask_user_question",
                "task",
                "apply_patch",
            ] {
                assert!(d.contains(&name));
            }
        }
    }
    let mut cmd = tokio::process::Command::new("/host/pi");
    harnesses::codemode_launch_args(&mut cmd, Path::new("/host/private/lifecycle.mjs")).unwrap();
    let args = cmd
        .as_std()
        .get_args()
        .map(|s| s.to_str().unwrap())
        .collect::<Vec<_>>();
    for n in [
        "--no-builtin-tools",
        "--no-extensions",
        "--no-skills",
        "--no-prompt-templates",
        "--no-themes",
        "--offline",
        "--extension",
        "/host/private/lifecycle.mjs",
    ] {
        assert!(args.contains(&n));
    }
    assert!(
        cmd.as_std()
            .get_envs()
            .any(|(k, v)| k == "SAKTI_PI_CODEMODE_ONLY" && v == Some(std::ffi::OsStr::new("1")))
    );
    assert!(harnesses::admit_codemode_event(
        &json!({"toolName":"sakti_codemode"})
    ));
    assert!(!harnesses::admit_codemode_event(
        &json!({"toolName":"sakti_codemode","parentToolCallId":"nested"})
    ));
    for name in ["read", "codemode", "bash"] {
        assert!(!harnesses::admit_codemode_event(&json!({"toolName":name})));
    }
    for key in ["pi", "codex", "mistral-vibe"] {
        assert!(harnesses::roles::codemode_ready(key).is_ok());
    }
    for key in ["antigravity", "unknown"] {
        assert_eq!(
            harnesses::roles::codemode_ready(key),
            Err(sakti_runtime_contract::RunErrorCode::PolicyUnsupported)
        );
    }
}

fn codemode_parity_config(
    root: &Path,
    repo: &Path,
    pinned_commit: Option<String>,
    scope: db::activity::Scope,
    role: CodemodeRole,
    turn_id: &str,
) -> harnesses::toolkits::codemode::port::CodemodePortConfig {
    let policy = Arc::new(PathPolicy {
        role,
        host_data_dir: root.to_path_buf(),
        home_dir: None,
        projects: vec![ProjectMount {
            project_id: "proj-1".into(),
            name: "demo".into(),
            worktree_root: repo.to_path_buf(),
            pinned_commit,
        }],
        other_registered_project_roots: vec![],
        allowed_external_roots: None,
    });
    harnesses::toolkits::codemode::port::CodemodePortConfig {
        scope,
        conversation_id: "conv-parity".into(),
        turn_id: turn_id.into(),
        policy,
        registry: Arc::new(CodemodeRegistry::default()),
        domain: None,
        index: None,
        events: Arc::new(Events::default()),
        supervisor: Supervisor::with_helper_bin(root, &helper()).unwrap(),
    }
}

fn init_parity_db(root: &Path) {
    let conn = db::open(root.join("host.sqlite3"), db::Policy::ServiceStartup).unwrap();
    let tx = db::begin_immediate(&conn).unwrap();
    db::plan::migrate(&tx).unwrap();
    tx.commit().unwrap();
    conn.execute_batch(concat!(
        "PRAGMA foreign_keys = OFF;\n",
        include_str!("../sql/migrations/005-delivery-gate.sql"),
        "\n",
        include_str!("../sql/migrations/006-specify.sql"),
        "\n",
        include_str!("../sql/migrations/007-build.sql"),
        "\n",
        include_str!("../sql/migrations/010a-lifecycle.sql"),
        "\n",
        include_str!("../sql/migrations/010d-verify.sql"),
        "\n",
        include_str!("../sql/migrations/startup-agent-roles.sql"),
        "\nPRAGMA foreign_keys = ON;\n",
    ))
    .unwrap();
    db::activity::install(&conn).unwrap();
    db::codemode::install(&conn).unwrap();
}

fn seed_running_plan_turn(root: &Path, turn_id: &str, selection: &sakti_protocol::AgentSelection) {
    let conn = db::open(root.join("host.sqlite3"), db::Policy::Delivery).unwrap();
    conn.execute(
        "UPDATE plan_turns SET status = 'completed' WHERE status = 'running'",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO plan_turns(request_id, status, user_text) VALUES(?1, 'running', 'hi')",
        [turn_id],
    )
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO plan_answer_selections(request_id, selection_json, configured, explicit)
         VALUES(?1, ?2, 1, 1)",
        rusqlite::params![turn_id, serde_json::to_string(selection).unwrap()],
    )
    .unwrap();
}

fn seed_running_verify_run(root: &Path, run_id: &str, selection: &sakti_protocol::AgentSelection) {
    let conn = db::open(root.join("host.sqlite3"), db::Policy::Delivery).unwrap();
    let mission_id = format!("m-{run_id}");
    let build_id = format!("b-{run_id}");
    let review_id = format!("r-{run_id}");
    conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO specify_approvals(mission_id, revision) VALUES(?1, 1)",
        [&mission_id],
    )
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO mission_delivery_gate(mission_id, spec_revision, approved_revision, build_id)
         VALUES(?1, 1, 1, ?2)",
        rusqlite::params![mission_id, build_id],
    )
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO build_authorizations(build_id, mission_id, revision, specification, state, error)
         VALUES(?1, ?2, 1, '{}', 'ready', NULL)",
        rusqlite::params![build_id, mission_id],
    )
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO lifecycle_state(build_id, phase, round, version, review_id, resume_required, blocker)
         VALUES(?1, 'verify', 1, 1, ?2, 0, NULL)",
        rusqlite::params![build_id, review_id],
    )
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO lifecycle_reviews(review_id, build_id, round, input_json, verdict_json)
         VALUES(?1, ?2, 1, '{}', NULL)",
        rusqlite::params![review_id, build_id],
    )
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO verify_runs(run_id, review_id, kind, direction, state, partial_text, error_code, dispatch)
         VALUES(?1, ?2, 'review', NULL, 'running', '', NULL, NULL)",
        rusqlite::params![run_id, review_id],
    )
    .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO verify_reviewer_bindings(run_id, selection_json) VALUES(?1, ?2)",
        rusqlite::params![run_id, serde_json::to_string(selection).unwrap()],
    )
    .unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
}

fn seed_plan_notification(
    root: &Path,
    turn_id: &str,
    notif_id: &str,
    selection: &sakti_protocol::AgentSelection,
) {
    seed_running_plan_turn(root, turn_id, selection);
    let conn = db::open(root.join("host.sqlite3"), db::Policy::Delivery).unwrap();
    db::codemode::insert_onboarding_notification(
        &conn,
        &db::codemode::OnboardingNotification {
            notification_id: notif_id.into(),
            project_id: "proj-1".into(),
            project_name: "demo".into(),
            root_path: "/tmp/demo".into(),
            branch: "main".into(),
            commit_oid: "1111111111111111111111111111111111111111".into(),
            summary: "Onboarded demo.".into(),
            captain_handoff: "Ready for Captain.".into(),
            changed_files: vec!["AGENTS.md".into()],
            scripts: vec!["check".into()],
            workflow_skills: vec!["tdd".into()],
            created_ms: 1,
        },
    )
    .unwrap();
}

fn notification_is_undelivered(root: &Path, notif_id: &str) -> bool {
    let conn = db::open(root.join("host.sqlite3"), db::Policy::Observation).unwrap();
    db::codemode::list_undelivered_onboarding_notifications(&conn)
        .unwrap()
        .iter()
        .any(|n| n.notification_id == notif_id)
}

fn init_parity_repo(repo: &Path) -> String {
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {:?}", out.stderr);
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q", "-b", "main"]);
    fs::write(repo.join("note.txt"), "codex-vibe-ok\n").unwrap();
    git(&["add", "note.txt"]);
    git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=t@localhost",
        "commit",
        "-qm",
        "baseline",
    ]);
    git(&["rev-parse", "HEAD"])
}

#[tokio::test]
async fn codex_codemode_exchange_parity_and_guards() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use sakti_protocol::{AgentConfiguration, AgentSelection};
    use sakti_runtime_contract::{
        DispatchState as D, RunErrorCode as E, RunEvent, RunPurpose, RunRequest,
    };
    use std::{
        collections::BTreeMap,
        os::unix::fs::{DirBuilderExt, PermissionsExt},
    };

    let _guard = PROCESSES.lock().await;
    let base = std::env::temp_dir().join(format!("sakti-codex-cm-{}", uuid::Uuid::new_v4()));
    fs::DirBuilder::new().mode(0o700).create(&base).unwrap();
    let base = base.canonicalize().unwrap();
    let root = base.join("root");
    let repo = base.join("repo");
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    fs::DirBuilder::new().mode(0o700).create(&repo).unwrap();
    let head = init_parity_repo(&repo);
    let plan_cwd = root.join("plan-cwd");
    fs::DirBuilder::new().mode(0o700).create(&plan_cwd).unwrap();

    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"none"}"#);
    let payload = URL_SAFE_NO_PAD.encode(
        br#"{"exp":4102444800,"https://api.openai.com/auth":{"chatgpt_account_id":"ws","chatgpt_user_id":"usr"}}"#,
    );
    let jwt = format!("{header}.{payload}.sig");
    let auth = base.join("auth.json");
    fs::write(
        &auth,
        json!({"auth_mode":"chatgpt","last_refresh":"2026-01-01T00:00:00Z",
            "tokens":{"account_id":"ws","id_token":jwt,"access_token":jwt,"refresh_token":"x"}})
        .to_string(),
    )
    .unwrap();
    fs::set_permissions(&auth, fs::Permissions::from_mode(0o600)).unwrap();

    let script = base.join("fake-codex");
    let err_log = base.join("fake-codex.err");
    fs::write(
        &script,
        r#"#!/usr/bin/env python3
import json, os, socket, sys, traceback
from pathlib import Path
mode = Path(sys.argv[0]).with_suffix(".mode").read_text().strip()
err_path = Path(sys.argv[0]).with_suffix(".err")
if sys.argv[1:] == ["debug", "models", "--bundled"]:
    print(json.dumps({"models": [{"slug": "gpt-6-luna", "shell_type": "shell_command",
        "tool_mode": "auto", "apply_patch_tool_type": "freeform",
        "experimental_supported_tools": ["apply_patch"], "supports_search_tool": True,
        "multi_agent_version": "v2"}]}))
    sys.exit(0)

def send(o):
    sys.stdout.write(json.dumps(o) + "\n")
    sys.stdout.flush()

def parse_session_cfg():
    cfg = {}
    for i, arg in enumerate(sys.argv):
        if arg == "-c":
            key, v = sys.argv[i + 1].split("=", 1)
            node = cfg
            parts = key.split(".")
            for part in parts[:-1]:
                node = node.setdefault(part, {})
            node[parts[-1]] = json.loads(v)
    return cfg

def mcp_rpc(sock_path, calls):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.connect(str(sock_path))
    f = s.makefile("rwb", buffering=0)
    def req(msg):
        f.write((json.dumps(msg) + "\n").encode())
    def recv():
        raw = f.readline()
        return json.loads(raw.decode()) if raw else None
    req({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"fake-codex","version":"1"}}})
    r1 = recv()
    assert r1["id"] == 1 and "result" in r1
    req({"jsonrpc":"2.0","method":"notifications/initialized"})
    out = []
    for idx, (method, params) in enumerate(calls, start=2):
        req({"jsonrpc":"2.0","id":idx,"method":method,"params":params})
        out.append(recv())
    s.close()
    return out

try:
    session_cfg = parse_session_cfg()
    mcp_socket = Path(session_cfg["mcp_servers"]["sakti"]["command"]).parent / "mcp"
    listed_tools = None

    for line in sys.stdin:
        m = json.loads(line)
        meth, mid, p = m.get("method"), m.get("id"), m.get("params") or {}
        if meth == "initialize":
            assert "--strict-config" in sys.argv
            send({"id": mid, "result": {"codexHome": os.environ["CODEX_HOME"],
                "platformFamily": "unix", "platformOs": "linux",
                "userAgent": "codex/0.176.0 (fixture)"}})
            if mode == "other_startup_status":
                send({"method": "mcpServer/startupStatus/updated", "params": {"name": "rogue", "status": "ready"}})
            else:
                send({"method": "mcpServer/startupStatus/updated", "params": {"name": "sakti", "status": "ready"}})
        elif meth == "account/read":
            send({"id": mid, "result": {"account": {"type": "chatgpt"}, "requiresOpenaiAuth": True,
                "userId": "usr", "workspaceRouting": {"chatgptAccountId": "ws"}}})
        elif meth == "model/list":
            send({"id": mid, "result": {"data": [{"id": "gpt-6-luna", "displayName": "Luna", "hidden": False,
                "supportedReasoningEfforts": [{"reasoningEffort": "low"}]}], "nextCursor": None}})
        elif meth == "config/read":
            assert p.get("includeLayers") is True
            cfg = json.loads(json.dumps(session_cfg))
            cfg["tools"] = {"web_search": None}
            origin_meta = {"name": {"type": "sessionFlags"}, "version": "sha256:fixture"}
            origins = {
                "tools.update_plan.enabled": origin_meta,
                "tools.experimental_request_user_input.enabled": origin_meta,
            }
            layers = [{"name": {"type": "sessionFlags"}, "version": "sha256:fixture", "config": session_cfg}]
            send({"id": mid, "result": {"config": cfg, "origins": origins, "layers": layers}})
        elif meth == "thread/start":
            cfg = p["config"]
            cat = json.loads(Path(cfg["model_catalog_json"]).read_text())
            model_entry = cat["models"][0]
            assert model_entry["shell_type"] == "disabled"
            assert model_entry["supports_search_tool"] is False
            assert model_entry["multi_agent_version"] == "disabled"
            assert model_entry["apply_patch_tool_type"] is None
            expected_ws = "disabled" if mode.startswith("verify_") else "live"
            assert cfg["web_search"] == expected_ws, (mode, cfg["web_search"])
            res = mcp_rpc(mcp_socket, [("tools/list", {})])[0]
            assert "result" in res, res
            listed_tools = res["result"]["tools"]
            assert [t["name"] for t in listed_tools] == ["sakti_codemode"]
            send({"id": mid, "result": {"thread": {"id": "t1", "cwd": p["cwd"], "ephemeral": True},
                "cwd": p["cwd"], "model": p["model"] or "gpt-6-luna", "modelProvider": "openai",
                "reasoningEffort": "low", "approvalPolicy": "never", "approvalsReviewer": "user",
                "sandbox": {"type": "readOnly", "networkAccess": False}}})
        elif meth == "mcpServerStatus/list":
            assert "serverName" not in p
            if mode == "extra_mcp_tool":
                tools = {"sakti_codemode": {"name": "sakti_codemode"}, "read": {"name": "read"}}
                data = [{"name": "sakti", "toolsError": None, "tools": tools}]
            elif mode == "extra_mcp_server":
                data = [
                    {"name": "sakti", "toolsError": None, "tools": {"sakti_codemode": {"name": "sakti_codemode"}}},
                    {"name": "rogue", "toolsError": None, "tools": {}},
                ]
            else:
                data = [{"name": "sakti", "toolsError": None, "tools": {"sakti_codemode": {"name": "sakti_codemode"}}}]
            send({"id": mid, "result": {"data": data, "nextCursor": None}})
        elif meth == "turn/start":
            if mode == "turn_start_rejected":
                send({"id": mid, "error": {"code": -32001, "message": "rejected before acceptance"}})
                continue
            prompt_text = "\n".join(item["text"] for item in p["input"])
            assert "sakti_codemode" in prompt_text
            assert "Sakti tools: none" not in prompt_text
            if mode == "captain_ok":
                assert "<sakti_project_onboarded" in prompt_text
            send({"id": mid, "result": {"turn": {"id": "u1", "status": "inProgress"}}})
            if mode == "forbidden_shell_item":
                send({"method": "item/started", "params": {"threadId": "t1", "turnId": "u1",
                    "item": {"id": "c1", "type": "commandExecution"}}})
                continue
            if mode == "forbidden_mcp_tool_item":
                send({"method": "item/started", "params": {"threadId": "t1", "turnId": "u1",
                    "item": {"id": "m1", "type": "mcpToolCall", "server": "sakti", "tool": "read"}}})
                continue
            if mode == "verify_web_search_denied":
                send({"method": "item/started", "params": {"threadId": "t1", "turnId": "u1",
                    "item": {"id": "w1", "type": "webSearch"}}})
                continue
            if mode == "captain_ok":
                send({"method": "item/started", "params": {"threadId": "t1", "turnId": "u1",
                    "item": {"id": "w1", "type": "webSearch"}}})
                send({"method": "item/completed", "params": {"threadId": "t1", "turnId": "u1",
                    "item": {"id": "w1", "type": "webSearch"}}})
            send({"method": "item/started", "params": {"threadId": "t1", "turnId": "u1",
                "item": {"id": "cm1", "type": "mcpToolCall", "server": "sakti", "tool": "sakti_codemode"}}})
            call_res = mcp_rpc(mcp_socket, [("tools/call", {
                "name": "sakti_codemode",
                "arguments": {"code": 'return await tools.read({path:"note.txt"})'},
            })])[0]
            assert "result" in call_res and call_res["result"].get("isError") is False, call_res
            out_text = call_res["result"]["content"][0]["text"]
            assert "codex-vibe-ok" in out_text, out_text
            send({"method": "item/completed", "params": {"threadId": "t1", "turnId": "u1",
                "item": {"id": "cm1", "type": "mcpToolCall", "server": "sakti", "tool": "sakti_codemode"}}})
            if mode == "captain_ok":
                send({"method": "item/agentMessage/delta", "params": {"threadId": "t1", "turnId": "u1",
                    "itemId": "msg1", "delta": "CODEX_OK:codex-vibe-ok"}})
            elif mode == "verify_suppressed_text":
                send({"method": "item/agentMessage/delta", "params": {"threadId": "t1", "turnId": "u1",
                    "itemId": "msg1", "delta": "SHOULD_NOT_STREAM"}})
            send({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": "u1", "status": "completed", "error": None}}})
except Exception:
    err_path.write_text(traceback.format_exc())
    raise
"#,
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let mode_file = script.with_extension("mode");

    let (_stop_tx, stop) = watch::channel(false);
    init_parity_db(&root);
    let host = harnesses::open(&root).unwrap();
    let selection = AgentSelection {
        profile_id: None,
        configuration: AgentConfiguration {
            agent_id: "codex".into(),
            model: Some("gpt-6-luna".into()),
            options: BTreeMap::from([("reasoning_effort".into(), "low".into())]),
        },
    };

    // 1. Captain Code Mode turn: real helper execution, webSearch allowed, notification marked delivered post-acceptance.
    let turn_ok = uuid::Uuid::new_v4().to_string();
    let notif_ok = uuid::Uuid::new_v4().to_string();
    seed_plan_notification(&root, &turn_ok, &notif_ok, &selection);
    fs::write(&mode_file, "captain_ok").unwrap();
    let (tx, mut rx) = mpsc::channel(16);
    let req = RunRequest {
        attempt_id: turn_ok.clone(),
        purpose: RunPurpose::Plan,
        cwd: plan_cwd.clone(),
        data_dir: root.clone(),
        selection: selection.clone(),
        instructions: "Captain test.".into(),
        history: Vec::new(),
        prompt: "Inspect note.txt".into(),
    };
    let cfg = codemode_parity_config(
        &root,
        &repo,
        None,
        db::activity::Scope::Plan,
        CodemodeRole::Captain,
        &turn_ok,
    );
    let res = harnesses::providers::codex::tests::run_codemode_with_test_login(
        &host,
        &script,
        &auth,
        req,
        cfg,
        tx,
        stop.clone(),
    )
    .await;
    assert!(
        res.is_ok(),
        "codex captain turn failed: {:?}\nfake-codex.err:\n{}",
        res.err(),
        fs::read_to_string(&err_log).unwrap_or_default()
    );
    let mut streamed = String::new();
    while let Ok(RunEvent::TextDelta(t)) = rx.try_recv() {
        streamed.push_str(&t);
    }
    assert_eq!(streamed, "CODEX_OK:codex-vibe-ok");
    assert!(
        !notification_is_undelivered(&root, &notif_ok),
        "accepted turn/start must mark notification delivered"
    );

    // 2. Verify Code Mode turn: web_search disabled, text deltas suppressed, tool-only empty text succeeds.
    for verify_mode in ["verify_tool_only", "verify_suppressed_text"] {
        let attempt = uuid::Uuid::new_v4().to_string();
        seed_running_verify_run(&root, &attempt, &selection);
        let verify_cwd = root.join(format!("verify-{attempt}"));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&verify_cwd)
            .unwrap();
        fs::write(&mode_file, verify_mode).unwrap();
        let (tx, mut rx) = mpsc::channel(16);
        let req = RunRequest {
            attempt_id: attempt.clone(),
            purpose: RunPurpose::Verify,
            cwd: verify_cwd,
            data_dir: root.clone(),
            selection: selection.clone(),
            instructions: "Verify test.".into(),
            history: Vec::new(),
            prompt: "Verify commit".into(),
        };
        let cfg = codemode_parity_config(
            &root,
            &repo,
            Some(head.clone()),
            db::activity::Scope::Verify,
            CodemodeRole::Verify,
            &attempt,
        );
        let res = harnesses::providers::codex::tests::run_codemode_with_test_login(
            &host,
            &script,
            &auth,
            req,
            cfg,
            tx,
            stop.clone(),
        )
        .await;
        assert!(
            res.is_ok(),
            "codex {verify_mode} failed: {:?}\nfake-codex.err:\n{}",
            res.err(),
            fs::read_to_string(&err_log).unwrap_or_default()
        );
        assert!(
            rx.try_recv().is_err(),
            "Verify must suppress streamed text deltas ({verify_mode})"
        );
    }

    // 3. Verify rejects webSearch item with PolicyUnsupported.
    {
        let attempt = uuid::Uuid::new_v4().to_string();
        seed_running_verify_run(&root, &attempt, &selection);
        let verify_cwd = root.join(format!("verify-{attempt}"));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&verify_cwd)
            .unwrap();
        fs::write(&mode_file, "verify_web_search_denied").unwrap();
        let (tx, _rx) = mpsc::channel(8);
        let req = RunRequest {
            attempt_id: attempt.clone(),
            purpose: RunPurpose::Verify,
            cwd: verify_cwd,
            data_dir: root.clone(),
            selection: selection.clone(),
            instructions: "Verify test.".into(),
            history: Vec::new(),
            prompt: "Verify commit".into(),
        };
        let cfg = codemode_parity_config(
            &root,
            &repo,
            Some(head.clone()),
            db::activity::Scope::Verify,
            CodemodeRole::Verify,
            &attempt,
        );
        let err = harnesses::providers::codex::tests::run_codemode_with_test_login(
            &host,
            &script,
            &auth,
            req,
            cfg,
            tx,
            stop.clone(),
        )
        .await
        .expect_err("verify webSearch must fail");
        assert_eq!(
            (err.code, err.dispatch),
            (E::PolicyUnsupported, D::Dispatched)
        );
    }

    // 4. Adversarial guards + rejected turn/start does NOT mark notification delivered.
    for (mode, expected) in [
        ("extra_mcp_tool", (E::PolicyUnsupported, D::NotDispatched)),
        ("extra_mcp_server", (E::PolicyUnsupported, D::NotDispatched)),
        (
            "other_startup_status",
            (E::PolicyUnsupported, D::NotDispatched),
        ),
        (
            "forbidden_shell_item",
            (E::PolicyUnsupported, D::Dispatched),
        ),
        (
            "forbidden_mcp_tool_item",
            (E::PolicyUnsupported, D::Dispatched),
        ),
        ("turn_start_rejected", (E::Protocol, D::Dispatched)),
    ] {
        let turn_id = uuid::Uuid::new_v4().to_string();
        let notif_id = uuid::Uuid::new_v4().to_string();
        if mode == "turn_start_rejected" {
            seed_plan_notification(&root, &turn_id, &notif_id, &selection);
        } else {
            seed_running_plan_turn(&root, &turn_id, &selection);
        }
        fs::write(&mode_file, mode).unwrap();
        let (tx, _rx) = mpsc::channel(8);
        let req = RunRequest {
            attempt_id: turn_id.clone(),
            purpose: RunPurpose::Plan,
            cwd: plan_cwd.clone(),
            data_dir: root.clone(),
            selection: selection.clone(),
            instructions: "Captain test.".into(),
            history: Vec::new(),
            prompt: "Guard test".into(),
        };
        let cfg = codemode_parity_config(
            &root,
            &repo,
            None,
            db::activity::Scope::Plan,
            CodemodeRole::Captain,
            &turn_id,
        );
        let err = harnesses::providers::codex::tests::run_codemode_with_test_login(
            &host,
            &script,
            &auth,
            req,
            cfg,
            tx,
            stop.clone(),
        )
        .await
        .err()
        .unwrap_or_else(|| panic!("mode {mode} must fail"));
        assert_eq!((err.code, err.dispatch), expected, "mode {mode}");
        if mode == "turn_start_rejected" {
            assert!(
                notification_is_undelivered(&root, &notif_id),
                "rejected turn/start must not mark notification delivered"
            );
        }
    }
    let _ = fs::remove_dir_all(&base);
}

#[tokio::test]
async fn vibe_codemode_exchange_parity_and_guards() {
    use sakti_protocol::{AgentConfiguration, AgentSelection};
    use sakti_runtime_contract::{
        DispatchState as D, RunErrorCode as E, RunEvent, RunPurpose, RunRequest,
    };
    use std::{
        collections::BTreeMap,
        os::unix::fs::{DirBuilderExt, PermissionsExt},
    };

    let _guard = PROCESSES.lock().await;
    let base = std::env::temp_dir().join(format!("sakti-vibe-cm-{}", uuid::Uuid::new_v4()));
    fs::DirBuilder::new().mode(0o700).create(&base).unwrap();
    let base = base.canonicalize().unwrap();
    let root = base.join("root");
    let repo = base.join("repo");
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    fs::DirBuilder::new().mode(0o700).create(&repo).unwrap();
    let head = init_parity_repo(&repo);
    let plan_cwd = root.join("plan-cwd");
    fs::DirBuilder::new().mode(0o700).create(&plan_cwd).unwrap();

    // Place fake Vibe 3.2.1 ACP peer at the exact managed venv location launch::candidates checks.
    let venv_bin = root.join("harnesses/mistral-vibe/3.2.1/.venv/bin");
    fs::create_dir_all(&venv_bin).unwrap();
    let script = venv_bin.join("vibe-acp");
    let mode_file = base.join("vibe.mode");
    fs::write(
        &script,
        format!(
            r#"#!/usr/bin/env python3
import json, os, socket, sys
from pathlib import Path
mode = Path({mode_path:?}).read_text().strip()

def send(o):
    sys.stdout.write(json.dumps(o) + "\n")
    sys.stdout.flush()

def mcp_rpc(method, params):
    sock_path = Path(os.environ["PYTHONPATH"]) / "mcp"
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.connect(str(sock_path))
    f = s.makefile("rwb", buffering=0)
    def req(msg):
        f.write((json.dumps(msg) + "\n").encode())
    def recv():
        raw = f.readline()
        return json.loads(raw.decode()) if raw else None
    req({{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{
        "protocolVersion":"2025-06-18","capabilities":{{}},"clientInfo":{{"name":"sakti-vibe","version":"1"}}}}}})
    r1 = recv()
    assert r1["id"] == 1 and "result" in r1
    req({{"jsonrpc":"2.0","method":"notifications/initialized"}})
    req({{"jsonrpc":"2.0","id":2,"method":method,"params":params}})
    r2 = recv()
    s.close()
    return r2

# Verify strict Code Mode profile environment and singleton catalog.
assert os.environ.get("SAKTI_VIBE_WORKFLOW_BRIDGE") == "1"
assert os.environ.get("SAKTI_VIBE_CODEMODE_ONLY") == "1"
assert os.environ.get("VIBE_ENABLE_MCP") == "false"
assert os.environ.get("VIBE_ENABLE_CONNECTORS") == "false"
assert os.environ.get("VIBE_ENABLED_TOOLS") == '["re:^$"]'
assert os.environ.get("VIBE_DISABLED_TOOLS") == '["*"]'
vibe_home = Path(os.environ["VIBE_HOME"])
cfg_toml = (vibe_home / "config.toml").read_text()
assert "enable_mcp = false" in cfg_toml and "re:^$" in cfg_toml
tools = json.loads((Path(os.environ["PYTHONPATH"]) / "tools.json").read_text())
assert [t["name"] for t in tools] == ["sakti_codemode"]

session_id = "vibe-sess-1"
model = "large"

def config_options():
    current_mode = "auto-approve" if mode == "auto_approve_mode" else "default"
    return [
        {{"id": "model", "name": "Model", "category": "model", "type": "select",
          "currentValue": model, "options": [{{"value": "large", "name": "Large"}}]}},
        {{"id": "mode", "name": "Mode", "category": "mode", "type": "select",
          "currentValue": current_mode, "options": [{{"value": current_mode, "name": current_mode}}]}},
    ]

for line in sys.stdin:
    req = json.loads(line)
    mid, meth, p = req["id"], req["method"], req.get("params") or {{}}
    if meth == "initialize":
        agent_name = "other" if mode == "wrong_agent_name" else "@mistralai/mistral-vibe"
        send({{"jsonrpc": "2.0", "id": mid, "result": {{
            "protocolVersion": 1,
            "agentInfo": {{"name": agent_name, "version": "3.2.1"}},
            "agentCapabilities": {{"_meta": {{"saktiTools": 1}}}},
        }}}})
    elif meth == "_auth/status":
        send({{"jsonrpc": "2.0", "id": mid, "result": {{"authenticated": True, "configError": None}}}})
    elif meth == "session/new":
        assert p == {{"cwd": os.getcwd(), "mcpServers": []}}
        if mode == "wrong_ready_name":
            r = mcp_rpc("_sakti/ready", {{"names": ["read"]}})
            assert r is None or "error" in r
        elif mode != "missing_ready":
            r = mcp_rpc("_sakti/ready", {{"names": ["sakti_codemode"]}})
            assert "result" in r, r
        send({{"jsonrpc": "2.0", "id": mid, "result": {{"sessionId": session_id, "configOptions": config_options()}}}})
    elif meth == "session/set_config_option":
        if p["configId"] == "model":
            model = p["value"]
        send({{"jsonrpc": "2.0", "id": mid, "result": {{"configOptions": config_options()}}}})
    elif meth == "session/prompt":
        prompt_text = "\n".join(b["text"] for b in p["prompt"])
        assert "sakti_codemode" in prompt_text
        assert "Sakti tools: none" not in prompt_text
        if mode == "captain_ok":
            assert "<sakti_project_onboarded" in prompt_text
        call_res = mcp_rpc("tools/call", {{
            "name": "sakti_codemode",
            "arguments": {{"code": 'return await tools.read({{path:"note.txt"}})'}},
        }})
        assert "result" in call_res and call_res["result"].get("isError") is False, call_res
        out_text = call_res["result"]["content"][0]["text"]
        assert "codex-vibe-ok" in out_text, out_text
        if mode == "captain_ok":
            send({{"jsonrpc": "2.0", "method": "session/update", "params": {{
                "sessionId": session_id,
                "update": {{"sessionUpdate": "agent_message_chunk", "content": {{"type": "text", "text": "VIBE_OK:codex-vibe-ok"}}}},
            }}}})
        elif mode == "verify_suppressed_text":
            send({{"jsonrpc": "2.0", "method": "session/update", "params": {{
                "sessionId": session_id,
                "update": {{"sessionUpdate": "agent_message_chunk", "content": {{"type": "text", "text": "SHOULD_NOT_STREAM"}}}},
            }}}})
        send({{"jsonrpc": "2.0", "id": mid, "result": {{"stopReason": "end_turn"}}}})
"#,
            mode_path = mode_file.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();

    let (_stop_tx, stop) = watch::channel(false);
    init_parity_db(&root);
    let host = harnesses::open(&root).unwrap();
    let selection = AgentSelection {
        profile_id: None,
        configuration: AgentConfiguration {
            agent_id: "mistral-vibe".into(),
            model: Some("large".into()),
            options: BTreeMap::new(),
        },
    };

    // 1. Captain Code Mode turn end-to-end through real codemode_port -> harnesses::mod.rs -> acp::session::exchange_codemode.
    let turn_ok = uuid::Uuid::new_v4().to_string();
    let notif_ok = uuid::Uuid::new_v4().to_string();
    seed_plan_notification(&root, &turn_ok, &notif_ok, &selection);
    fs::write(&mode_file, "captain_ok").unwrap();
    let port = harnesses::toolkits::codemode::port::codemode_port(
        &host,
        &turn_ok,
        selection.clone(),
        codemode_parity_config(
            &root,
            &repo,
            None,
            db::activity::Scope::Plan,
            CodemodeRole::Captain,
            &turn_ok,
        ),
    );
    let (tx, mut rx) = mpsc::channel(16);
    let req = RunRequest {
        attempt_id: turn_ok.clone(),
        purpose: RunPurpose::Plan,
        cwd: plan_cwd.clone(),
        data_dir: root.clone(),
        selection: selection.clone(),
        instructions: "Captain test.".into(),
        history: Vec::new(),
        prompt: "Inspect note.txt".into(),
    };
    let res = port(req, tx, stop.clone()).await;
    assert!(res.is_ok(), "vibe captain turn failed: {res:?}");
    let mut streamed = String::new();
    while let Ok(RunEvent::TextDelta(t)) = rx.try_recv() {
        streamed.push_str(&t);
    }
    assert_eq!(streamed, "VIBE_OK:codex-vibe-ok");
    assert!(
        !notification_is_undelivered(&root, &notif_ok),
        "accepted session/prompt must mark notification delivered"
    );

    // 2. Verify Code Mode turn: text deltas suppressed, tool-only empty text completes cleanly.
    for verify_mode in ["verify_tool_only", "verify_suppressed_text"] {
        let attempt = uuid::Uuid::new_v4().to_string();
        seed_running_verify_run(&root, &attempt, &selection);
        let verify_cwd = root.join(format!("verify-{attempt}"));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&verify_cwd)
            .unwrap();
        fs::write(&mode_file, verify_mode).unwrap();
        let port = harnesses::toolkits::codemode::port::codemode_port(
            &host,
            &attempt,
            selection.clone(),
            codemode_parity_config(
                &root,
                &repo,
                Some(head.clone()),
                db::activity::Scope::Verify,
                CodemodeRole::Verify,
                &attempt,
            ),
        );
        let (tx, mut rx) = mpsc::channel(16);
        let req = RunRequest {
            attempt_id: attempt.clone(),
            purpose: RunPurpose::Verify,
            cwd: verify_cwd,
            data_dir: root.clone(),
            selection: selection.clone(),
            instructions: "Verify test.".into(),
            history: Vec::new(),
            prompt: "Verify commit".into(),
        };
        let res = port(req, tx, stop.clone()).await;
        assert!(res.is_ok(), "vibe {verify_mode} failed: {res:?}");
        assert!(
            rx.try_recv().is_err(),
            "Verify must suppress streamed text deltas ({verify_mode})"
        );
    }

    // 3. Adversarial fail-closed guards (zero fallback to NO_SAKTI_TOOLS or legacy ACP).
    for mode in [
        "missing_ready",
        "wrong_ready_name",
        "auto_approve_mode",
        "wrong_agent_name",
    ] {
        let turn_id = uuid::Uuid::new_v4().to_string();
        let notif_id = uuid::Uuid::new_v4().to_string();
        if mode == "missing_ready" {
            seed_plan_notification(&root, &turn_id, &notif_id, &selection);
        } else {
            seed_running_plan_turn(&root, &turn_id, &selection);
        }
        fs::write(&mode_file, mode).unwrap();
        let port = harnesses::toolkits::codemode::port::codemode_port(
            &host,
            &turn_id,
            selection.clone(),
            codemode_parity_config(
                &root,
                &repo,
                None,
                db::activity::Scope::Plan,
                CodemodeRole::Captain,
                &turn_id,
            ),
        );
        let (tx, _rx) = mpsc::channel(8);
        let req = RunRequest {
            attempt_id: turn_id.clone(),
            purpose: RunPurpose::Plan,
            cwd: plan_cwd.clone(),
            data_dir: root.clone(),
            selection: selection.clone(),
            instructions: "Captain test.".into(),
            history: Vec::new(),
            prompt: "Guard test".into(),
        };
        let err = port(req, tx, stop.clone())
            .await
            .err()
            .unwrap_or_else(|| panic!("vibe mode {mode} must fail"));
        assert_eq!(
            (err.code, err.dispatch),
            (E::PolicyUnsupported, D::NotDispatched),
            "mode {mode}"
        );
        if mode == "missing_ready" {
            assert!(
                notification_is_undelivered(&root, &notif_id),
                "unready bridge must not mark notification delivered"
            );
        }
    }

    // 4. Antigravity stays fail-closed on Code Mode.
    {
        let agy_sel = AgentSelection {
            profile_id: None,
            configuration: AgentConfiguration {
                agent_id: "antigravity".into(),
                model: None,
                options: BTreeMap::new(),
            },
        };
        let turn_id = uuid::Uuid::new_v4().to_string();
        seed_running_plan_turn(&root, &turn_id, &agy_sel);
        let port = harnesses::toolkits::codemode::port::codemode_port(
            &host,
            &turn_id,
            agy_sel.clone(),
            codemode_parity_config(
                &root,
                &repo,
                None,
                db::activity::Scope::Plan,
                CodemodeRole::Captain,
                &turn_id,
            ),
        );
        let (tx, _rx) = mpsc::channel(8);
        let req = RunRequest {
            attempt_id: turn_id.clone(),
            purpose: RunPurpose::Plan,
            cwd: plan_cwd.clone(),
            data_dir: root.clone(),
            selection: agy_sel,
            instructions: "Captain test.".into(),
            history: Vec::new(),
            prompt: "Agy denied".into(),
        };
        let err = port(req, tx, stop.clone())
            .await
            .expect_err("antigravity must stay fail-closed");
        assert_eq!(
            (err.code, err.dispatch),
            (E::PolicyUnsupported, D::NotDispatched)
        );
    }

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn vibe_workflow_site_forwards_codemode_output_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("check_site.py");
    let workflow_site = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src/harnesses/providers/vibe/workflow-site.py");
    fs::write(
        &script,
        format!(
            r#"
import asyncio, importlib.util, json, os, sys, types
from dataclasses import dataclass

os.environ["SAKTI_VIBE_CODEMODE_ONLY"] = "1"
os.environ.pop("SAKTI_VIBE_WORKFLOW_BRIDGE", None)

vibe = types.ModuleType("vibe")
vibe.__version__ = "3.2.1"
app_server = types.ModuleType("vibe.app_server")
cpt = types.ModuleType("vibe.app_server._client_provided_tools")
local = types.ModuleType("vibe.app_server.local")

@dataclass
class ClientToolDefinition:
    namespace: str
    name: str
    description: str
    input_schema: dict
    model_access: str

@dataclass
class ClientToolError:
    message: str
    details: object = None

@dataclass
class ClientToolResult:
    output: object = None
    error: object = None

@dataclass
class ClientTools:
    definitions: list
    runner: object
    timeout: int

class LocalHarnessHost:
    async def connect(self, options): return None
    async def start(self, options): return None

cpt.ClientToolDefinition = ClientToolDefinition
cpt.ClientToolError = ClientToolError
cpt.ClientToolResult = ClientToolResult
cpt.ClientTools = ClientTools
local.LocalHarnessHost = LocalHarnessHost
sys.modules["vibe"] = vibe
sys.modules["vibe.app_server"] = app_server
sys.modules["vibe.app_server._client_provided_tools"] = cpt
sys.modules["vibe.app_server.local"] = local

spec = importlib.util.spec_from_file_location("workflow_site", {site:?})
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

@dataclass
class Caller:
    session_id: str = "s1"
    root_session_id: str = "s1"
    parent_session_id: object = None

@dataclass
class Call:
    name: str
    input: dict
    caller: Caller

async def main():
    runner = mod.SaktiTools("/unused")
    responses = [
        {{
            "content": [{{"type": "text", "text": "hello from helper"}}],
            "structuredContent": {{"script_id": "sc1", "status": "completed", "truncated": False}},
            "isError": False,
        }},
        {{
            "content": [{{"type": "text", "text": "syntax error in script"}}],
            "structuredContent": {{"code": "script_rejected"}},
            "isError": True,
        }},
    ]
    async def fake_request(method, params):
        assert method == "tools/call" and params["name"] == "sakti_codemode"
        return responses.pop(0)
    runner.request = fake_request

    ok = await runner.call_tool(Call("sakti.sakti_codemode", {{"code": "return 1"}}, Caller()))
    assert ok.error is None
    assert ok.output["output"] == "hello from helper"
    assert ok.output["script_id"] == "sc1"

    err = await runner.call_tool(Call("sakti.sakti_codemode", {{"code": "bad"}}, Caller()))
    assert err.error is not None
    assert err.error.message == "syntax error in script"
    assert err.error.details == {{"code": "script_rejected"}}

    denied = await runner.call_tool(Call("sakti.read", {{}}, Caller()))
    assert denied.error is not None and "Code Mode" in denied.error.message

asyncio.run(main())
"#,
            site = workflow_site.display()
        ),
    )
    .unwrap();
    let status = std::process::Command::new("python3")
        .arg("-B")
        .arg(&script)
        .status()
        .expect("python3 available");
    assert!(status.success(), "workflow-site.py check failed");
}
