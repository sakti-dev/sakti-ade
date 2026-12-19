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
