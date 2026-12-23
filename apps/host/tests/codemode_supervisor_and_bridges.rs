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
#[allow(dead_code, reason = "Standalone tests mount selected Host modules")]
#[path = "../src/db/shared.rs"]
mod db;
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
use harnesses::catalog;
use harnesses::toolkits::{
    codemode::{CodemodeRegistry, roles::CodemodeRole, supervisor::*},
    workspace::paths::{PathPolicy, ProjectMount},
};
use reylo::sqlx::{self, Connection as _, SqliteConnection};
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
    async fn new() -> Self {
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
        let mut c = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::ServiceStartup)
            .await
            .unwrap();
        db::activity::install_sqlx(&mut c).await.unwrap();
        db::codemode::install_sqlx(&mut c).await.unwrap();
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
    async fn conn(&self) -> SqliteConnection {
        db::connect_sqlite(&self.root.join("host.sqlite3"), db::Policy::Observation)
            .await
            .unwrap()
    }
    async fn run(&self, code: &str) -> SupervisorOutcome {
        let (_keep, rx) = watch::channel(false);
        self.sup
            .execute(self.ctx.clone(), json!({"code":code}), rx)
            .await
            .unwrap()
    }
}
// Copy real guide/discovery bodies out of the model-facing strings, not
// handwritten substitutes. The fallback invoker needs no CodeDB or API key.
#[tokio::test]
async fn copyable_guide_named_discovery_and_legacy_text_use_the_real_helper() {
    let _serial = PROCESSES.lock().await;
    let h = Host::new().await;
    fs::write(
        h.ctx.policy.projects[0].worktree_root.join("AGENTS.md"),
        "Use the local fixture.\n",
    )
    .unwrap();
    let guide = h
        .ctx
        .registry
        .render_prompt_instructions(CodemodeRole::BuildWorker, "tool");
    for prefix in ["One result: ", "Multiple results: "] {
        let code = guide.lines().find_map(|s| s.strip_prefix(prefix)).unwrap();
        assert!(code.starts_with("return text("));
        let result = h.run(code).await;
        assert_eq!(result.status, Status::Completed, "{}", result.model_text);
        assert!(!result.model_text.contains("Script error"));
    }
    let discovery = h.run(r#"return text(await api("ls"));"#).await;
    let body = discovery
        .model_text
        .lines()
        .find(|s| s.starts_with("return text(await ls("))
        .unwrap();
    let listed = h.run(body).await;
    assert_eq!(listed.status, Status::Completed, "{}", listed.model_text);
    assert!(listed.model_text.contains("note"));
    for body in ["text('once-only');", "return text('once-only');"] {
        let result = h.run(body).await;
        assert_eq!(result.status, Status::Completed);
        assert_eq!(result.model_text.matches("once-only").count(), 1);
        assert!(!result.model_text.contains("undefined"));
    }
}

#[tokio::test]
async fn anchored_model_view_edits_the_actual_file_and_raw_fallback_preserves_whitespace() {
    let _serial = PROCESSES.lock().await;
    let h = Host::new().await;
    let path = h.ctx.policy.projects[0].worktree_root.join("note");
    fs::write(&path, "alpha\n  two\n\tthree\n").unwrap();
    let out = h.run("return text(await read({path:'note'}));").await;
    assert_eq!(out.status, Status::Completed, "{}", out.model_text);
    let header = out
        .model_text
        .lines()
        .find(|s| s.starts_with("[note#"))
        .unwrap();
    assert!(out.model_text.contains("2:  two"));
    assert_eq!(out.model_text.matches("alpha").count(), 1);
    let raw = db::activity::read_sqlx(&mut h.conn().await, h.ctx.scope, &h.ctx.turn_id, true)
        .await
        .unwrap()
        .unwrap();
    let receipt: Value =
        serde_json::from_str(raw.calls[0].detail_preview.as_deref().unwrap()).unwrap();
    assert_eq!(receipt["content"], "alpha\n  two\n\tthree");
    assert!(
        receipt["anchored_content"]
            .as_str()
            .unwrap()
            .starts_with(header)
    );

    let edit = json!(format!("{header}\nPUT 2.=2:\n+  middle"));
    let changed = h
        .run(&format!(
            "return text(await hashline_edit({{input:{edit}}}));"
        ))
        .await;
    assert_eq!(changed.status, Status::Completed, "{}", changed.model_text);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "alpha\n  middle\n\tthree\n"
    );

    let raw = h
        .run("return text(await read({path:'note',format:'raw',offset:3,limit:1}));")
        .await;
    assert!(raw.model_text.contains("\tthree") && !raw.model_text.contains("[note#"));
    let out = h.run(r#"const r=await read({path:'note',format:'raw',offset:3,limit:1});
if (!r.content.includes('\tthree') || r.anchored_content !== undefined) throw Error("unexpected raw page");
const old = r.content.split('\n')[0];
return text(await edit({path:'note',edits:[{old_text:old,new_text:'\tfinal'}]}));"#).await;
    assert_eq!(out.status, Status::Completed, "{}", out.model_text);
    let out = h.run(r#"const r=await read({path:'note',format:'raw',offset:2,limit:1});
const old=r.content.split('\n')[0];
return text(await apply_patch({input:'*** Begin Patch\n*** Update File: note\n@@\n-'+old+'\n+  patched\n*** End Patch'}));"#).await;
    assert_eq!(out.status, Status::Completed, "{}", out.model_text);
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "alpha\n  patched\n\tfinal\n"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_vm_workspace_store_activity_and_overflow_http() {
    let _serial = PROCESSES.lock().await;
    let h = Host::new().await;
    let first=h.run(r#"const [file,hits]=await Promise.all([read({path:"note"}), grep({pattern:"mountain",path:"."})]);
text(file.content); text(hits.total_shown); text(await api("codedb")); console.log("logged"); store("k",{v:1}); return "end";"#).await;
    assert_eq!(first.status, Status::Completed, "{}", first.model_text);
    for word in [
        "cold mountain",
        "codedb.",
        "logged",
        "<console_output>",
        "end",
    ] {
        assert!(first.model_text.contains(word), "{word}");
    }
    let activity = db::activity::read_sqlx(&mut h.conn().await, h.ctx.scope, &h.ctx.turn_id, true)
        .await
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
        sqlx::query_scalar::<_, i64>(
            "SELECT error_line FROM codemode_runs WHERE script_id=?1 AND status='failed'",
        )
        .bind(&bad.script_id)
        .fetch_one(&mut h.conn().await)
        .await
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
    documented: bool,
}
impl DomainDispatcher for Block {
    fn docs(&self, _: CodemodeRole) -> Vec<harnesses::toolkits::codemode::declarations::ToolDoc> {
        use harnesses::toolkits::codemode::catalog::{doc, object};
        if !self.documented {
            return Vec::new();
        }
        vec![doc(
            "barrier",
            None,
            "Wait at the fixture barrier.",
            "",
            "{id:'one'}",
            object("id:s"),
            json!({}),
        )]
    }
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

#[tokio::test]
async fn real_vm_rejects_a_granted_tool_without_a_declaration() {
    let _serial = PROCESSES.lock().await;
    let mut host = Host::new().await;
    let (seen, mut calls) = mpsc::unbounded_channel();
    host.ctx.domain = Some(Arc::new(Block {
        seen,
        gate: Arc::new(Semaphore::new(1)),
        documented: false,
    }));
    let (_stop, cancel) = watch::channel(false);
    let outcome = host
        .sup
        .execute(
            host.ctx.clone(),
            json!({"code":"await barrier({id:'one'})"}),
            cancel,
        )
        .await;
    assert!(matches!(outcome, Err(ref error) if error == "missing domain declaration"));
    assert!(calls.try_recv().is_err());
}

#[tokio::test]
async fn assessment_discovers_granted_domain_tool_without_workspace_access() {
    let _serial = PROCESSES.lock().await;
    let mut host = Host::new().await;
    host.ctx.scope = db::activity::Scope::Specify;
    Arc::make_mut(&mut host.ctx.policy).role = CodemodeRole::Assessment;
    let (seen, mut calls) = mpsc::unbounded_channel();
    host.ctx.domain = Some(Arc::new(Block {
        seen,
        gate: Arc::new(Semaphore::new(1)),
        documented: true,
    }));
    let result = host
        .run(
            r#"const signature = await api("barrier");
if (!signature.includes("barrier(args:")) throw Error(signature);
if (typeof read !== "undefined" || typeof codedb !== "undefined") throw Error("workspace tools leaked");
return await barrier({id:"one"});"#,
        )
        .await;
    assert_eq!(result.status, Status::Completed, "{}", result.model_text);
    assert_eq!(calls.try_recv().unwrap(), "one");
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
    .unwrap_or_else(|_| panic!("Timed out waiting for fixture file {}", path.display()))
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_vm_fifo_domain_parallel_and_cancel() {
    let _serial = PROCESSES.lock().await;
    let mut h = Host::new().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let gate = Arc::new(Semaphore::new(0));
    h.ctx.domain = Some(Arc::new(Block {
        seen: tx,
        gate: gate.clone(),
        documented: true,
    }));
    let mut running = vec![];
    for i in 0..4 {
        let id = i.to_string();
        let code = format!("return await barrier({{id:'{id}'}});");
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
        "return await barrier({id:'expired'});".into(),
        1000,
    );
    assert_eq!(queued.await.unwrap().status, Status::TimedOut);
    assert!(rx.try_recv().is_err());
    // Admission is shared across separately constructed Supervisor handles.
    let other = Supervisor::with_helper_bin(&h.root, &helper()).unwrap();
    let (_keep, fifth) = start(
        other,
        h.ctx.clone(),
        "return await barrier({id:'fifth'});".into(),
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
        "return await Promise.all([barrier({id:'a'}),barrier({id:'b'})]);".into(),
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
    let groups: Vec<(Option<String>, i64)> = sqlx::query_as(
        "SELECT parallel_group,duration_ms FROM conversation_tool_calls WHERE parent_script_id=?1 ORDER BY ordinal",
    )
    .bind(both.script_id)
    .fetch_all(&mut h.conn().await)
    .await
    .unwrap();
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
    let h = Host::new().await;
    // Production initializes containment before any concurrent helper admission.
    harnesses::recover_owned_scopes(&h.root).unwrap();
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
            let got: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM codemode_runs WHERE code=?1 AND status=?2",
            )
            .bind(code)
            .bind(status)
            .fetch_one(&mut h.conn().await)
            .await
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
    for role in [Captain, LeaderSpecify] {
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
    for role in [BuildWorker, Verify, SubagentExplore, SubagentGeneral] {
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

async fn init_parity_db(root: &Path) {
    let mut conn = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::ServiceStartup)
        .await
        .unwrap();
    let mut tx = conn.begin_with("BEGIN IMMEDIATE").await.unwrap();
    db::plan::create_fixture_sqlx(&mut tx).await.unwrap();
    tx.commit().await.unwrap();
    sqlx::raw_sql(concat!(
        "PRAGMA foreign_keys = OFF;\n",
        include_str!("fixtures/schema/delivery-gate.sql"),
        "\n",
        include_str!("fixtures/schema/specify.sql"),
        "\n",
        include_str!("fixtures/schema/build.sql"),
        "\n",
        include_str!("fixtures/schema/lifecycle.sql"),
        "\n",
        include_str!("fixtures/schema/verify.sql"),
        "\n",
        include_str!("fixtures/schema/agent-roles.sql"),
        "\nPRAGMA foreign_keys = ON;\n",
    ))
    .execute(&mut conn)
    .await
    .unwrap();
    db::activity::install_sqlx(&mut conn).await.unwrap();
    db::codemode::install_sqlx(&mut conn).await.unwrap();
}

async fn seed_running_plan_turn(
    root: &Path,
    turn_id: &str,
    selection: &sakti_protocol::AgentSelection,
) {
    let mut conn = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Delivery)
        .await
        .unwrap();
    sqlx::query("UPDATE plan_turns SET status = 'completed' WHERE status = 'running'")
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO plan_turns(request_id, status, user_text) VALUES(?1, 'running', 'hi')",
    )
    .bind(turn_id)
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query(
        "INSERT OR REPLACE INTO plan_answer_selections(request_id, selection_json, configured, explicit)
         VALUES(?1, ?2, 1, 1)",
    )
    .bind(turn_id)
    .bind(serde_json::to_string(selection).unwrap())
    .execute(&mut conn)
    .await
    .unwrap();
}

async fn seed_running_verify_run(
    root: &Path,
    run_id: &str,
    selection: &sakti_protocol::AgentSelection,
) {
    let mut conn = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Delivery)
        .await
        .unwrap();
    let mission_id = format!("m-{run_id}");
    let build_id = format!("b-{run_id}");
    let review_id = format!("r-{run_id}");
    sqlx::query("PRAGMA foreign_keys = OFF;")
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query("INSERT OR REPLACE INTO specify_approvals(mission_id, revision) VALUES(?1, 1)")
        .bind(&mission_id)
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query(
        "INSERT OR REPLACE INTO mission_delivery_gate(mission_id, spec_revision, approved_revision, build_id)
         VALUES(?1, 1, 1, ?2)",
    )
    .bind(&mission_id)
    .bind(&build_id)
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query(
        "INSERT OR REPLACE INTO build_authorizations(build_id, mission_id, revision, specification, state, error)
         VALUES(?1, ?2, 1, '{}', 'ready', NULL)",
    )
    .bind(&build_id)
    .bind(&mission_id)
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query(
        "INSERT OR REPLACE INTO lifecycle_state(build_id, phase, round, version, review_id, resume_required, blocker)
         VALUES(?1, 'verify', 1, 1, ?2, 0, NULL)",
    )
    .bind(&build_id)
    .bind(&review_id)
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query(
        "INSERT OR REPLACE INTO lifecycle_reviews(review_id, build_id, round, input_json, verdict_json)
         VALUES(?1, ?2, 1, '{}', NULL)",
    )
    .bind(&review_id)
    .bind(&build_id)
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query(
        "INSERT OR REPLACE INTO verify_runs(run_id, review_id, kind, direction, state, partial_text, error_code, dispatch)
         VALUES(?1, ?2, 'review', NULL, 'running', '', NULL, NULL)",
    )
    .bind(run_id)
    .bind(&review_id)
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query(
        "INSERT OR REPLACE INTO verify_reviewer_bindings(run_id, selection_json) VALUES(?1, ?2)",
    )
    .bind(run_id)
    .bind(serde_json::to_string(selection).unwrap())
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query("PRAGMA foreign_keys = ON;")
        .execute(&mut conn)
        .await
        .unwrap();
}

async fn seed_plan_notification(
    root: &Path,
    turn_id: &str,
    notif_id: &str,
    selection: &sakti_protocol::AgentSelection,
) {
    seed_running_plan_turn(root, turn_id, selection).await;
    let mut conn = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Delivery)
        .await
        .unwrap();
    db::onboarding_outbox::insert_onboarding_notification_sqlx(
        &mut conn,
        &db::onboarding_outbox::OnboardingNotification {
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
    .await
    .unwrap();
}

async fn notification_is_undelivered(root: &Path, notif_id: &str) -> bool {
    let mut conn = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Observation)
        .await
        .unwrap();
    db::onboarding_outbox::list_undelivered_onboarding_notifications_sqlx(&mut conn)
        .await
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
    fs::write(&script, include_str!("worker_codemode_peers/codex.py")).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let mode_file = script.with_extension("mode");

    let (_stop_tx, stop) = watch::channel(false);
    init_parity_db(&root).await;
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
    seed_plan_notification(&root, &turn_ok, &notif_ok, &selection).await;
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
        !notification_is_undelivered(&root, &notif_ok).await,
        "accepted turn/start must mark notification delivered"
    );

    // 2. Verify Code Mode turn: web_search disabled, text deltas suppressed, tool-only empty text succeeds.
    for verify_mode in ["verify_tool_only", "verify_suppressed_text"] {
        let attempt = uuid::Uuid::new_v4().to_string();
        seed_running_verify_run(&root, &attempt, &selection).await;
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
        seed_running_verify_run(&root, &attempt, &selection).await;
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
            seed_plan_notification(&root, &turn_id, &notif_id, &selection).await;
        } else {
            seed_running_plan_turn(&root, &turn_id, &selection).await;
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
                notification_is_undelivered(&root, &notif_id).await,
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
    let mode_file = script.with_extension("mode");
    fs::write(&script, include_str!("worker_codemode_peers/vibe.py")).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();

    let (_stop_tx, stop) = watch::channel(false);
    init_parity_db(&root).await;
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
    seed_plan_notification(&root, &turn_ok, &notif_ok, &selection).await;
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
        !notification_is_undelivered(&root, &notif_ok).await,
        "accepted session/prompt must mark notification delivered"
    );

    // 2. Verify Code Mode turn: text deltas suppressed, tool-only empty text completes cleanly.
    for verify_mode in ["verify_tool_only", "verify_suppressed_text"] {
        let attempt = uuid::Uuid::new_v4().to_string();
        seed_running_verify_run(&root, &attempt, &selection).await;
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
            seed_plan_notification(&root, &turn_id, &notif_id, &selection).await;
        } else {
            seed_running_plan_turn(&root, &turn_id, &selection).await;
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
                notification_is_undelivered(&root, &notif_id).await,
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
        seed_running_plan_turn(&root, &turn_id, &agy_sel).await;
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
