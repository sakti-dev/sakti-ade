//! One disposable VM per script. The run owner (not its caller) owns admission,
//! the managed child, pending receipts, and the final transaction.
use super::{
    CodemodeRegistry,
    codedb_tools::{CodeDbError, CodeDbInvoker, unindexed_response},
    formatter,
    paths::PathPolicy,
    roles::{CodemodeRole, capabilities},
};
use crate::{
    db::{
        self,
        activity::{self, Scope},
        codemode as receipts,
    },
    harnesses::ProcessTree,
};
use rusqlite::{Connection, params};
use sakti_codemode_helper::ipc::{self, *};
use sakti_protocol::{
    CodemodeScriptStatus as Status, CodemodeScriptSummary, ToolActivity, ToolKind, ToolStatus,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    pin::Pin,
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::BufReader,
    process::{ChildStdin, ChildStdout, Command},
    sync::{Semaphore, mpsc, oneshot, watch},
    task::JoinSet,
    time::{Instant, sleep_until, timeout},
};
use uuid::Uuid;

pub(crate) const MAX_CONCURRENT_HELPERS: usize = 4;
static SLOTS: Semaphore = Semaphore::const_new(MAX_CONCURRENT_HELPERS);
const GRACE: Duration = Duration::from_secs(2);
type Result<T> = std::result::Result<T, String>;
pub(crate) type WriteLeaseFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Box<dyn Send>>> + Send + 'a>>;
type Reply<'a> = Pin<Box<dyn Future<Output = Result<Value>> + Send + 'a>>;

pub(crate) trait SupervisorEvents: Send + Sync {
    fn on_script_updated(&self, _script: CodemodeScriptSummary) {}
    fn on_tool_started(&self, _tool: ToolActivity) {}
    fn on_tool_finished(&self, _tool: ToolActivity) {}
}
pub(crate) struct NoopEvents;
impl SupervisorEvents for NoopEvents {}

tokio::task_local! { pub(crate) static CALL_ORDINAL: u32; }
tokio::task_local! { pub(crate) static PARENT_DOMAIN: Arc<dyn DomainDispatcher>; }
/// Implementations receive only named grants; irreversible effects need an admission fence.
pub(crate) trait DomainDispatcher: Send + Sync {
    fn core_write_guard<'a>(&'a self, _cancel: watch::Receiver<bool>) -> WriteLeaseFuture<'a> {
        Box::pin(async { Ok(Box::new(()) as Box<dyn Send>) })
    }
    fn filter_core(&self, _name: &str, _args: &Value, value: Value) -> Result<Value> {
        Ok(value)
    }
    fn docs(&self, _role: CodemodeRole) -> Vec<super::declarations::ToolDoc> {
        Vec::new()
    }
    fn current(&self) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        Box::pin(async { true })
    }

    fn names(&self, role: CodemodeRole) -> Vec<String>;
    fn dispatch<'a>(
        &'a self,
        role: CodemodeRole,
        name: &'a str,
        args: Value,
        cancel: watch::Receiver<bool>,
    ) -> Reply<'a>;
}
pub(crate) trait LocalIndex: Send + Sync {
    fn query<'a>(&'a self, root: &'a Path, tool: &'a str, args: Value) -> Reply<'a>;
}
struct Index(Option<Arc<dyn LocalIndex>>);
impl CodeDbInvoker for Index {
    async fn invoke(
        &self,
        root: &Path,
        name: &str,
        args: Value,
    ) -> std::result::Result<Value, CodeDbError> {
        match &self.0 {
            Some(i) => i.query(root, name, args).await.map_err(CodeDbError),
            None => Ok(unindexed_response()),
        }
    }
}
#[derive(Clone)]
pub(crate) struct RunContext {
    pub(crate) scope: Scope,
    pub(crate) conversation_id: String,
    pub(crate) turn_id: String,
    pub(crate) policy: Arc<PathPolicy>,
    pub(crate) registry: Arc<CodemodeRegistry>,
    pub(crate) domain: Option<Arc<dyn DomainDispatcher>>,
    pub(crate) index: Option<Arc<dyn LocalIndex>>,
    pub(crate) events: Arc<dyn SupervisorEvents>,
}
#[derive(Clone)]
pub(crate) struct Supervisor(Arc<Inner>);
struct Inner {
    root: PathBuf,
    bin: PathBuf,
}
#[derive(Debug)]
pub(crate) struct SupervisorOutcome {
    pub(crate) script_id: String,
    pub(crate) status: Status,
    pub(crate) model_text: String,
    pub(crate) truncated: bool,
    pub(crate) overflow_artifact_id: Option<String>,
    pub(crate) duration_ms: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    code: String,
    timeout_ms: Option<u64>,
    max_output_tokens: Option<u64>,
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}
fn validated(root: &Path, p: &Path) -> Result<PathBuf> {
    if !p.is_absolute() || !root.is_absolute() {
        return Err("absolute Host paths required".into());
    }
    let m = std::fs::symlink_metadata(p).map_err(err)?;
    let p = p.canonicalize().map_err(err)?;
    let missions = root.canonicalize().map_err(err)?.join("missions");
    // A root-owned deployment (e.g. Nix store) and a user-owned install are both valid.
    if !m.is_file()
        || m.mode() & 0o111 == 0
        || m.mode() & 0o022 != 0
        || (m.uid() != 0 && m.uid() != unsafe { libc::geteuid() })
        || p.starts_with(missions)
    {
        return Err("untrusted Code Mode helper".into());
    }
    Ok(p)
}
pub(crate) fn resolve_helper_bin(data_root: &Path) -> Result<PathBuf> {
    let exe = std::env::current_exe().map_err(err)?;
    let bin = validated(data_root, &exe.with_file_name("sakti-codemode-helper"))?;
    for parent in bin.parent().into_iter().flat_map(Path::ancestors) {
        if parent.join(".git").try_exists().map_err(err)? {
            return Err("Refusing to run a production helper from a checkout".into());
        }
        let m = std::fs::metadata(parent).map_err(err)?;
        if m.uid() != 0 && m.uid() != unsafe { libc::geteuid() }
            || m.mode() & 0o022 != 0 && !(m.uid() == 0 && m.mode() & 0o1000 != 0)
        {
            return Err("Untrusted helper parent directory".into());
        }
    }
    Ok(bin)
}
struct Run {
    id: String,
    ctx: RunContext,
    start: Instant,
    deadline: Instant,
    began_ms: u64,
    input: Input,
    catalog: CatalogMeta,
    domains: BTreeSet<String>,
    discovery: CodemodeRegistry,
}
impl Run {
    fn notify(&self, c: &Connection) -> Result<()> {
        let summary = receipts::list_runs_for_turn(c, self.ctx.scope, &self.ctx.turn_id)
            .map_err(err)?
            .into_iter()
            .find(|s| s.script_id == self.id)
            .ok_or("missing script receipt")?;
        self.ctx.events.on_script_updated(summary);
        Ok(())
    }
}
fn terminal(status: FinishStatus, why: &str) -> ExecutionResult {
    ExecutionResult {
        status,
        items: vec![],
        console: vec![],
        store_writes: None,
        duration_ms: 0,
        error: Some(ScriptErrorInfo {
            code: "host".into(),
            message: why.into(),
            line: None,
            column: None,
        }),
    }
}
async fn stopping(cancel: &mut watch::Receiver<bool>) {
    let _ = cancel.wait_for(|v| *v).await;
}
impl Supervisor {
    pub(crate) fn new(root: &Path) -> Result<Self> {
        Self::with_helper_bin(root, &resolve_helper_bin(root)?)
    }
    pub(crate) fn with_helper_bin(root: &Path, helper_bin: &Path) -> Result<Self> {
        Ok(Self(Arc::new(Inner {
            root: root.canonicalize().map_err(err)?,
            bin: validated(root, helper_bin)?,
        })))
    }
    pub(crate) async fn execute(
        &self,
        ctx: RunContext,
        args: Value,
        cancel: watch::Receiver<bool>,
    ) -> Result<SupervisorOutcome> {
        let start = Instant::now();
        let input: Input = serde_json::from_value(args).map_err(err)?;
        if input.code.trim().is_empty() || input.code.len() > 512 * 1024 {
            return Err("invalid Code Mode source".into());
        }
        let role = ctx.policy.role;
        let scoped = matches!(
            (ctx.scope, role),
            (Scope::Plan, CodemodeRole::Captain)
                | (Scope::Onboarding, CodemodeRole::ProjectOnboarding)
                | (
                    Scope::Specify,
                    CodemodeRole::LeaderSpecify
                        | CodemodeRole::LeaderBuild
                        | CodemodeRole::LeaderDone
                )
                | (Scope::Worker, CodemodeRole::BuildWorker)
                | (Scope::Verify, CodemodeRole::Verify)
                | (
                    Scope::Subagent,
                    CodemodeRole::SubagentExplore | CodemodeRole::SubagentGeneral
                )
        );
        if !scoped || ctx.policy.host_data_dir != self.0.root {
            return Err("Code Mode scope mismatch".into());
        }
        let caps = capabilities(role);
        let duration = input
            .timeout_ms
            .unwrap_or(caps.default_timeout_ms)
            .clamp(1_000, caps.max_timeout_ms);
        let mut catalog = CatalogMeta {
            tools: vec![],
            namespaces: vec![],
        };
        let mut namespaces = BTreeSet::new();
        for t in ctx.registry.visible(role).filter(|t| !t.is_mcp) {
            catalog.tools.push(t.name.clone());
            namespaces.extend(t.namespace.clone());
        }
        let mut domains = BTreeSet::new();
        if let Some(d) = &ctx.domain {
            for n in d.names(role) {
                if n.is_empty()
                    || n.len() > 64
                    || !n.as_bytes()[0].is_ascii_lowercase()
                    || !n
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                    || matches!(
                        n.as_str(),
                        "sakti_codemode" | "codemode" | "then" | "constructor" | "prototype"
                    )
                    || (n == "bash" && !caps.allow_bash)
                    || (matches!(n.as_str(), "subagent" | "delegate_subagent")
                        && !caps.allow_subagents)
                    || ctx.registry.tools.get(&n).is_some_and(|t| !t.is_mcp)
                    || (ctx.registry.tools.contains_key(&n) && !caps.allow_additive_native_tools)
                    || !domains.insert(n.clone())
                {
                    return Err("invalid domain grant".into());
                }
                catalog.tools.push(n);
            }
        }
        // Discovery is per-run and separate from the core executor. Documented domain
        // names never enter the registry which authorizes a core filesystem binding.
        let mut discovery = CodemodeRegistry {
            tools: ctx.registry.tools.clone(),
            namespaces: ctx.registry.namespaces.clone(),
            locks: Default::default(),
        };
        if let Some(d) = &ctx.domain {
            for doc in d.docs(role) {
                if !domains.contains(&doc.name)
                    || doc.is_mcp
                    || discovery.tools.contains_key(&doc.name)
                {
                    return Err("invalid domain declaration".into());
                }
                if let Some(ns) = &doc.namespace {
                    namespaces.insert(ns.clone());
                    discovery.namespaces.entry(ns.clone()).or_insert_with(|| {
                        super::catalog::ns(
                            ns,
                            "Role-specific Host bindings.",
                            "Use the exact granted signatures.",
                        )
                    });
                }
                discovery.tools.insert(doc.name.clone(), doc);
            }
        }
        catalog.namespaces.extend(namespaces);
        let run = Arc::new(Run {
            id: Uuid::new_v4().to_string(),
            ctx,
            start,
            deadline: start + Duration::from_millis(duration),
            began_ms: activity::now(),
            input,
            catalog,
            domains,
            discovery,
        });
        let this = self.clone();
        let (caller, dropped) = oneshot::channel::<()>();
        let owner = tokio::spawn(async move { this.owned(run, cancel, dropped).await });
        // Dropping this future closes 'dropped' without aborting the cleanup owner.
        let outcome = owner.await.map_err(err)?;
        drop(caller);
        outcome
    }

    async fn owned(
        &self,
        run: Arc<Run>,
        mut cancel: watch::Receiver<bool>,
        mut dropped: oneshot::Receiver<()>,
    ) -> Result<SupervisorOutcome> {
        // Register with the fair semaphore before starting SQLite I/O.
        let permit = async {
            tokio::select! { biased;
                _ = &mut dropped => Err(FinishStatus::Aborted),
                _ = stopping(&mut cancel) => Err(FinishStatus::Aborted),
                _ = sleep_until(run.deadline) => Err(FinishStatus::TimedOut),
                p = SLOTS.acquire() => Ok(p.expect("static semaphore never closes")),
            }
        };
        let root = self.0.root.clone();
        let r = run.clone();
        let initial = async move {
            tokio::task::spawn_blocking(move || -> Result<_> {
                let c = db::open(root.join("host.sqlite3"),db::Policy::Worker).map_err(err)?;
                let tx = db::begin_immediate(&c).map_err(err)?;
                let ordinal = tx.query_row("SELECT coalesce(max(ordinal),0)+1 FROM codemode_runs WHERE scope=?1 AND turn_id=?2",params![r.ctx.scope.key(),r.ctx.turn_id],|v| v.get(0)).map_err(err)?;
                receipts::insert_run(&tx,receipts::NewRun { script_id:&r.id,scope:r.ctx.scope,conversation_id:&r.ctx.conversation_id,turn_id:&r.ctx.turn_id,ordinal,code:&r.input.code,started_ms:r.began_ms }).map_err(err)?;
                tx.commit().map_err(err)?;
                r.notify(&c)
            }).await.map_err(err)?
        };
        let (permit, init) = tokio::join!(biased; permit,initial);
        init?;
        let result = match permit {
            Err(status) => terminal(status, "Stopped before admission"),
            Ok(_permit)
                if *cancel.borrow()
                    || matches!(
                        dropped.try_recv(),
                        Err(oneshot::error::TryRecvError::Closed)
                    ) =>
            {
                terminal(FinishStatus::Aborted, "Cancelled before spawn")
            }
            Ok(_permit) if Instant::now() >= run.deadline => {
                terminal(FinishStatus::TimedOut, "Deadline expired before spawn")
            }
            Ok(permit) => {
                let (stop, stopped) = watch::channel(None);
                let (revoke, _) = watch::channel(false);
                let cleanup_revoke = revoke.clone();
                let r = run.clone();
                let inner = self.0.clone();
                // Only four admitted jobs can occupy blocking lanes. Host watchdog and
                // caller cancellation run independently, including during managed launch.
                let runtime = tokio::runtime::Handle::current();
                let mut job = tokio::task::spawn_blocking(move || {
                    runtime.block_on(launch(inner, r, permit, stopped, cleanup_revoke))
                });
                let status = tokio::select! { biased;
                    _ = &mut dropped => Some(FinishStatus::Aborted),
                    _ = stopping(&mut cancel) => Some(FinishStatus::Aborted),
                    _ = sleep_until(run.deadline) => Some(FinishStatus::TimedOut),
                    output = &mut job => return self.finish(run,output.map_err(err)?).await,
                };
                revoke.send_replace(true);
                stop.send_replace(status);
                // The cleanup owner may already have accepted Finished. Its bounded
                // post-Finished wait is not additional JS execution time.
                job.await.map_err(err)?
            }
        };
        self.finish(run, result).await
    }
    async fn finish(&self, r: Arc<Run>, result: ExecutionResult) -> Result<SupervisorOutcome> {
        let root = self.0.root.clone();
        tokio::task::spawn_blocking(move || finish(&root, &r, result))
            .await
            .map_err(err)?
    }
}

// If reaping cannot be proven, quarantine the slot. Never treat an errored wait
// or a panicking run owner as evidence the helper process exited.
struct Slot(Option<tokio::sync::SemaphorePermit<'static>>);
impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            p.forget();
        }
    }
}
async fn launch(
    inner: Arc<Inner>,
    r: Arc<Run>,
    permit: tokio::sync::SemaphorePermit<'static>,
    mut stop: watch::Receiver<Option<FinishStatus>>,
    revoke: watch::Sender<bool>,
) -> ExecutionResult {
    let failed = |msg: &str| terminal(FinishStatus::Failed, msg);
    let setup = || -> Result<_> {
        let c = db::open(inner.root.join("host.sqlite3"), db::Policy::Worker).map_err(err)?;
        let store =
            receipts::load_store_snapshot(&c, r.ctx.scope, &r.ctx.conversation_id).map_err(err)?;
        let scratch = tempfile::Builder::new()
            .prefix("codemode-")
            .tempdir_in(&inner.root)
            .map_err(err)?;
        let exe = validated(&inner.root, &inner.bin)?;
        let mut cmd = Command::new(exe);
        cmd.env_clear()
            .current_dir(scratch.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        Ok((cmd, scratch, store, c))
    };
    let Ok((cmd, _scratch, store, c)) = setup() else {
        return failed("Could not prepare Code Mode helper");
    };
    if let Some(cause) = stop.borrow().clone() {
        return terminal(cause, "Stopped before spawn");
    }
    if Instant::now() >= r.deadline {
        return terminal(FinishStatus::TimedOut, "Deadline expired before spawn");
    }
    let Ok(mut tree) = ProcessTree::managed(cmd, &inner.root, Some(&r.id)) else {
        return failed("Managed helper unavailable");
    };
    let mut slot = Slot(Some(permit));
    let mut calls = Calls::default();
    let cap = revoke.subscribe();
    let result = if tree.verify().is_err() {
        failed("Managed process identity unavailable")
    } else if let (Some(stdin), Some(stdout)) = (tree.child.stdin.take(), tree.child.stdout.take())
    {
        let (input, frames, reader, writer) = pipes(stdin, stdout);
        let eval = HostToHelper::Eval {
            code: r.input.code.clone(),
            catalog_meta: r.catalog.clone(),
            store_snapshot: store,
            limits: RuntimeLimits {
                timeout_ms: ms(r.deadline.saturating_duration_since(Instant::now())).max(1),
                ..Default::default()
            },
        };
        let task = async {
            input.send(eval).await.map_err(err)?;
            calls.drive(&c, &r, &input, frames, cap).await
        };
        let result = tokio::select! { biased;
            cause = stop.wait_for(Option::is_some) => terminal(cause.ok().and_then(|v|(*v).clone()).unwrap_or(FinishStatus::Aborted),"Host stopped the script"),
            _ = sleep_until(r.deadline) => terminal(FinishStatus::TimedOut,"Host wall-clock limit"),
            v = task => v.unwrap_or_else(|_| failed("Helper protocol or receipt error")),
        };
        revoke.send_replace(true);
        if !matches!(result.status, FinishStatus::Completed) {
            let _ = timeout(
                Duration::from_millis(100),
                input.send(HostToHelper::Abort {
                    reason: "Script stopped".into(),
                }),
            )
            .await;
        }
        drop(input);
        // Preserve ordinary helper exit. If it wedges, managed reap kills the group.
        let _ = timeout(GRACE, tree.child.wait()).await;
        reader.abort();
        writer.abort();
        let _ = tokio::join!(reader, writer);
        result
    } else {
        failed("Helper pipes unavailable")
    };
    revoke.send_replace(true);
    let reaped = tree.reap().await.is_ok();
    if reaped {
        drop(slot.0.take());
    }
    // Never detach an admitted filesystem mutation. Waiting for its syscall and
    // lock guard is intentional, even if the JS root no longer exists.
    let drained = calls.drain(&c, &r).await;
    if !reaped || drained.is_err() {
        failed("Helper cleanup or child receipt settlement failed")
    } else {
        result
    }
}
type ReaderTask = tokio::task::JoinHandle<()>;
fn pipes(
    stdin: ChildStdin,
    stdout: ChildStdout,
) -> (
    mpsc::Sender<HostToHelper>,
    mpsc::Receiver<HelperToHost>,
    ReaderTask,
    ReaderTask,
) {
    let (frame_tx, frames) = mpsc::channel(1);
    let (input, mut input_rx) = mpsc::channel(2);
    // read_frame/write_frame are not cancellation-safe mid-frame. A single owner
    // per pipe runs complete frames even as the script handles parallel calls.
    let reader = tokio::spawn(async move {
        let mut out = BufReader::new(stdout);
        while let Ok(Some(f)) = ipc::read_frame(&mut out).await {
            if frame_tx.send(f).await.is_err() {
                break;
            }
        }
    });
    let writer = tokio::spawn(async move {
        let mut sink = stdin;
        while let Some(f) = input_rx.recv().await {
            if ipc::write_frame(&mut sink, &f).await.is_err() {
                break;
            }
        }
    });
    (input, frames, reader, writer)
}
struct Pending {
    started: Instant,
    tool: ToolActivity,
}
#[derive(Default)]
struct Calls {
    jobs: JoinSet<(u64, ToolOutcome)>,
    active: BTreeMap<u64, Pending>,
    seen: BTreeSet<u64>,
}
fn denied(message: &str) -> ToolOutcome {
    ToolOutcome::Err {
        code: "tool_error".into(),
        message: message.into(),
        details: None,
    }
}
fn clipped(s: &str, n: usize) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(n)
        .collect()
}
impl Calls {
    fn check_id(&mut self, id: u64) -> Result<()> {
        if self.seen.len() >= ipc::DEFAULT_MAX_TOTAL_CALLS
            || id != self.seen.len() as u64 + 1
            || !self.seen.insert(id)
        {
            return Err("invalid helper call sequence".into());
        }
        Ok(())
    }
    async fn drive(
        &mut self,
        c: &Connection,
        r: &Arc<Run>,
        input: &mpsc::Sender<HostToHelper>,
        mut frames: mpsc::Receiver<HelperToHost>,
        cap: watch::Receiver<bool>,
    ) -> Result<ExecutionResult> {
        loop {
            tokio::select! { biased;
                frame = frames.recv() => match frame.ok_or("missing terminal helper frame")? {
                    HelperToHost::Finished(result) => return Ok(result),
                    HelperToHost::DiscoveryCall{call_id,args} => {
                        self.check_id(call_id)?;
                        let outcome = match r.discovery.handle_api_call(r.ctx.policy.role,&args) {
                            Ok(text)=> DiscoveryOutcome::Ok{text}, Err(message)=>DiscoveryOutcome::Err{message}
                        };
                        input.send(HostToHelper::DiscoveryResult{call_id,outcome}).await.map_err(err)?;
                    }
                    HelperToHost::ToolCall{call_id,name,args} => {
                        self.check_id(call_id)?;
                        if self.active.len() >= ipc::DEFAULT_MAX_CONCURRENT_CALLS {return Err("concurrent call limit".into());}
                        if !r.catalog.tools.contains(&name) {
                            input.send(HostToHelper::ToolResult{call_id,outcome:denied("Unavailable in this role")}).await.map_err(err)?;
                            continue;
                        }
                        let Some(child) = self.start(c,r,&name,&args,call_id)? else {
                            input.send(HostToHelper::ToolResult{call_id,outcome:denied("Turn activity limit reached")}).await.map_err(err)?;
                            continue;
                        };
                        r.ctx.events.on_tool_started(child.tool.clone());
                        let ordinal=child.tool.ordinal;
                        self.active.insert(call_id,child);
                        let r = r.clone();
                        let cap = cap.clone();
                        self.jobs.spawn(async move {
                            let outcome = CALL_ORDINAL.scope(ordinal,dispatch(&r,&name,args,cap)).await;
                            (call_id,outcome)
                        });
                    }
                },
                job = self.jobs.join_next(), if !self.jobs.is_empty() => {
                    let (id,outcome) = job.ok_or("lost task")?.map_err(err)?;
                    self.settle(c,r,id,&outcome)?;
                    input.send(HostToHelper::ToolResult{call_id:id,outcome}).await.map_err(err)?;
                }
            }
        }
    }

    fn start(
        &mut self,
        c: &Connection,
        r: &Run,
        name: &str,
        args: &Value,
        call_id: u64,
    ) -> Result<Option<Pending>> {
        let ctx = &r.ctx;
        let kind = match name {
            "read" | "ls" | "git_show" => ToolKind::Read,
            "find" | "grep" => ToolKind::Search,
            "edit" => ToolKind::Edit,
            "move" | "rm" | "write" => ToolKind::Write,
            "bash" => ToolKind::Command,
            _ => ToolKind::Other,
        };
        let path = args["path"].as_str().map(|s| clipped(s, 256));
        let project = args["project"]
            .as_str()
            .map(|s| clipped(s, 128))
            .or_else(|| {
                if let [p] = ctx.policy.projects.as_slice() {
                    Some(p.project_id.clone())
                } else {
                    None
                }
            });
        let group = self.active.values().next().map(|p| {
            p.tool
                .parallel_group
                .clone()
                .unwrap_or_else(|| format!("{}:{call_id}", r.id))
        });
        let tx = db::begin_immediate(c).map_err(err)?;
        let ordinal = activity::start_child(
            &tx,
            ctx.scope,
            &ctx.turn_id,
            name,
            activity::now(),
            activity::ChildCallMeta {
                kind: kind.clone(),
                path: path.as_deref(),
                parent_script_id: Some(&r.id),
                project: project.as_deref(),
                target_summary: Some(name),
                detail_preview: None,
                parallel_group: group.as_deref(),
            },
        )
        .map_err(err)?;
        let Some(ordinal) = ordinal else {
            return Ok(None);
        };
        if let Some(group) = &group {
            for p in self
                .active
                .values_mut()
                .filter(|p| p.tool.parallel_group.is_none())
            {
                tx.execute("UPDATE conversation_tool_calls SET parallel_group=?1 WHERE scope=?2 AND turn_id=?3 AND ordinal=?4 AND parent_script_id=?5",params![group,ctx.scope.key(),ctx.turn_id,p.tool.ordinal,r.id]).map_err(err)?;
                p.tool.parallel_group = Some(group.clone());
            }
        }
        tx.commit().map_err(err)?;
        Ok(Some(Pending {
            started: Instant::now(),
            tool: ToolActivity {
                ordinal,
                kind,
                name: Some(name.to_owned()),
                path,
                status: ToolStatus::Running,
                explore_run: None,
                parent_script_id: Some(r.id.clone()),
                project,
                target_summary: Some(name.into()),
                detail_preview: None,
                duration_ms: None,
                parallel_group: group,
            },
        }))
    }
    fn settle(&mut self, c: &Connection, r: &Run, id: u64, out: &ToolOutcome) -> Result<()> {
        let p = self
            .active
            .get_mut(&id)
            .ok_or("unrecognized call settlement")?;
        let (failed, preview) = match out {
            ToolOutcome::Ok { .. } => (false, "Completed".to_string()),
            ToolOutcome::Err { message, .. } => (true, clipped(message, 256)),
        };
        let elapsed = ms(p.started.elapsed());
        activity::settle_child(
            c,
            r.ctx.scope,
            &r.ctx.turn_id,
            p.tool.ordinal,
            failed,
            Some(elapsed),
            Some(&preview),
        )
        .map_err(err)?;
        p.tool.status = if failed {
            ToolStatus::Failed
        } else {
            ToolStatus::Completed
        };
        p.tool.duration_ms = Some(elapsed);
        p.tool.detail_preview = Some(preview);
        r.ctx.events.on_tool_finished(p.tool.clone());
        self.active.remove(&id);
        Ok(())
    }
    async fn drain(&mut self, c: &Connection, r: &Run) -> Result<()> {
        let mut error = None;
        while let Some(job) = self.jobs.join_next().await {
            if let Ok((id, outcome)) = job
                && let Err(e) = self.settle(c, r, id, &outcome)
            {
                error = Some(e);
            }
        }
        for id in self.active.keys().copied().collect::<Vec<_>>() {
            if let Err(e) = self.settle(c, r, id, &denied("Script stopped")) {
                error = Some(e);
            }
        }
        error.map_or(Ok(()), Err)
    }
}
async fn dispatch(
    r: &Run,
    name: &str,
    args: Value,
    mut stop: watch::Receiver<bool>,
) -> ToolOutcome {
    if *stop.borrow() || Instant::now() >= r.deadline {
        return denied("Script stopped");
    }
    if let Some(domain) = &r.ctx.domain
        && !domain.current().await
    {
        return denied("Grant revoked");
    }
    if r.domains.contains(name) {
        let Some(d) = &r.ctx.domain else {
            return denied("Missing domain grant");
        };
        let cancel = stop.clone();
        return tokio::select! {biased;
            _ = stopping(&mut stop) => denied("Script stopped"),
            v = PARENT_DOMAIN.scope(d.clone(),d.dispatch(r.ctx.policy.role,name,args,cancel)) => match v {
                Ok(value) if d.current().await && !*stop.borrow()=>ToolOutcome::Ok{value},
                Ok(_)=>denied("Grant revoked"),Err(e)=>denied(&e)
            }
        };
    }
    let guard = if matches!(name, "edit" | "write" | "move" | "rm")
        && let Some(d) = &r.ctx.domain
    {
        match d.core_write_guard(stop.clone()).await {
            Ok(guard) => Some(guard),
            Err(e) => return denied(&e),
        }
    } else {
        None
    };
    match r
        .ctx
        .registry
        .execute_core_leased(
            &r.ctx.policy,
            name,
            args.clone(),
            &Index(r.ctx.index.clone()),
            stop,
            guard,
        )
        .await
    {
        Ok(value) => match &r.ctx.domain {
            Some(d) if !d.current().await => denied("Grant revoked"),
            Some(d) => match d.filter_core(name, &args, value) {
                Ok(value) => ToolOutcome::Ok { value },
                Err(e) => denied(&e),
            },
            None => ToolOutcome::Ok { value },
        },
        Err(e) => ToolOutcome::Err {
            code: e.0["code"].as_str().unwrap_or("tool_error").into(),
            message: e.0["message"]
                .as_str()
                .unwrap_or("Host binding rejected")
                .into(),
            details: Some(e.0),
        },
    }
}

fn finish(root: &Path, r: &Run, result: ExecutionResult) -> Result<SupervisorOutcome> {
    let c = db::open(root.join("host.sqlite3"), db::Policy::Worker).map_err(err)?;
    let publish = |result: &ExecutionResult| -> Result<SupervisorOutcome> {
        let elapsed = r.start.elapsed();
        let (status, format_status) = match result.status {
            FinishStatus::Completed => (Status::Completed, formatter::Status::Completed),
            FinishStatus::Failed => (Status::Failed, formatter::Status::Failed),
            FinishStatus::Stalled => (Status::Stalled, formatter::Status::Stalled),
            FinishStatus::Aborted => (Status::Aborted, formatter::Status::Aborted),
            FinishStatus::TimedOut => (Status::TimedOut, formatter::Status::TimedOut),
        };
        let console: Vec<_> = result.console.iter().map(|c| c.text.clone()).collect();
        let error = result.error.as_ref();
        let render = |artifact: Option<&str>| {
            formatter::format(
                formatter::ScriptOutput {
                    status: format_status,
                    elapsed,
                    items: &result.items,
                    console: &console,
                    error: error.map(|e| (e.message.as_str(), e.line.map(u64::from))),
                },
                r.input
                    .max_output_tokens
                    .map(|n| n.clamp(1, 20_000) as usize),
                artifact,
            )
        };
        let mut formatted = render(None);
        let now = activity::now();
        let mut tx = db::begin_immediate(&c).map_err(err)?;
        // Apply and validate the delta BEFORE publishing an overflow file; the whole
        // transaction rolls back on any failure, including an already-settled run.
        if status == Status::Completed
            && let Some(delta) = &result.store_writes
        {
            receipts::commit_store_delta(
                &mut tx,
                r.ctx.scope,
                &r.ctx.conversation_id,
                &delta.set,
                &delta.delete,
                now,
            )
            .map_err(err)?;
            let bytes:u64 = tx.query_row("SELECT coalesce(sum(length(CAST(key AS BLOB))+length(CAST(value_json AS BLOB))),0) FROM codemode_store WHERE scope=?1 AND conversation_id=?2",params![r.ctx.scope.key(),r.ctx.conversation_id],|row| row.get(0)).map_err(err)?;
            if bytes > ipc::DEFAULT_MAX_STORE_TOTAL_BYTES as u64 {
                return Err("Conversation store limit reached".into());
            }
        }
        let artifact = if let Some(full) = formatted.overflow_full_text.take() {
            let id = Uuid::new_v4().to_string();
            receipts::save_overflow_artifact(
                &tx,
                root,
                &id,
                r.ctx.scope,
                &r.ctx.conversation_id,
                &r.ctx.turn_id,
                Some(&r.id),
                full.as_bytes(),
                now,
            )?;
            formatted = render(Some(&id));
            Some(id)
        } else {
            None
        };
        let console_preview = (!console.is_empty()).then(|| clipped(&console.join("\n"), 4096));
        let value_preview = result.items.last().map(|s| clipped(s, 4096));
        if !receipts::finish_run(
            &tx,
            &r.id,
            receipts::RunOutcome {
                status,
                console_output: console_preview.as_deref(),
                return_preview: value_preview.as_deref(),
                error_message: error.map(|e| e.message.as_str()),
                error_line: error.and_then(|e| e.line).filter(|n| *n > 0),
                overflow_artifact_id: artifact.as_deref(),
                ended_ms: now,
            },
        )
        .map_err(err)?
        {
            return Err("Script already terminal".into());
        }
        tx.commit().map_err(err)?;
        Ok(SupervisorOutcome {
            script_id: r.id.clone(),
            status,
            model_text: formatted.text,
            truncated: formatted.truncated,
            overflow_artifact_id: artifact,
            duration_ms: ms(elapsed),
        })
    };
    let output = match publish(&result) {
        Ok(output) => output,
        Err(_) => publish(&terminal(
            FinishStatus::Failed,
            "Could not publish script outcome",
        ))?,
    };
    r.notify(&c)?;
    Ok(output)
}
