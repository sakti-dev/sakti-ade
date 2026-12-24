//! One disposable VM per script. The run owner (not its caller) owns admission,
//! the managed child, pending receipts, and the final transaction.
use super::super::super::ProcessTree;
use super::super::workspace::{ToolError, bash};
use super::approvals::{self, ApprovalBroker, DecisionResult, Lease, Ticket};
use super::{
    CodemodeRegistry,
    codedb_tools::{CodeDbError, CodeDbInvoker, unindexed_response},
    formatter,
    paths::PathPolicy,
    roles::{CodemodeRole, capabilities},
};
use crate::db::{
    self,
    activity::{self, Scope, queries},
    codemode as receipts,
};
use reylo::sqlx::{Connection as _, SqliteConnection};
use sakti_codemode_helper::ipc::{self, *};
use sakti_protocol::{
    CodemodeScriptStatus as Status, CodemodeScriptSummary, ToolActivity, ToolKind, ToolStatus,
};
use serde::Deserialize;
use serde_json::{Value, json};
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
// Parents can keep all shared slots while awaiting their children. A child
// cannot delegate again, so one reserved slot guarantees forward progress.
static CHILD_SLOT: Semaphore = Semaphore::const_new(1);
const GRACE: Duration = Duration::from_secs(2);
type Result<T> = std::result::Result<T, String>;
pub(crate) type WriteLeaseFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Box<dyn Send>>> + Send + 'a>>;
pub(crate) type Reply<'a> = Pin<Box<dyn Future<Output = Result<Value>> + Send + 'a>>;

pub(crate) trait SupervisorEvents: Send + Sync {
    fn index_status(&self, _event: sakti_protocol::CodemodeWsEvent) {}
    fn on_approval_pending(&self, _approval: sakti_protocol::PendingApprovalCard, _ordinal: u32) {}
    fn on_approval_resolved(&self, _approval_id: &str, _status: sakti_protocol::ApprovalStatus) {}
    fn on_script_updated(&self, _script: CodemodeScriptSummary) {}
    fn on_tool_started(&self, _tool: ToolActivity) {}
    fn on_tool_finished(&self, _tool: ToolActivity) {}
    fn on_tool_dispatched(&self, _ordinal: u32) {}
    fn on_tool_session_approved(&self, _ordinal: u32) {}
}
pub(crate) struct NoopEvents;
impl SupervisorEvents for NoopEvents {}

pub(crate) type WsPublish = Arc<
    dyn Fn(sakti_protocol::ConversationScope, &str, &str, sakti_protocol::CodemodeWsEvent)
        + Send
        + Sync,
>;

pub(crate) fn ws_scope(scope: Scope) -> sakti_protocol::ConversationScope {
    match scope {
        Scope::Plan => sakti_protocol::ConversationScope::Plan,
        Scope::Onboarding => sakti_protocol::ConversationScope::Onboarding,
        Scope::Specify => sakti_protocol::ConversationScope::Specify,
        Scope::Worker => sakti_protocol::ConversationScope::Worker,
        Scope::Verify => sakti_protocol::ConversationScope::Verify,
        Scope::Subagent => sakti_protocol::ConversationScope::Subagent,
    }
}

tokio::task_local! { pub(crate) static CALL_ORDINAL: u32; }
tokio::task_local! { pub(crate) static PARENT_DOMAIN: Arc<dyn DomainDispatcher>; }
tokio::task_local! { pub(crate) static PARENT_CONVERSATION: String; }
/// Implementations receive only named grants; irreversible effects need an admission fence.
pub(crate) trait DomainDispatcher: Send + Sync {
    fn admission_current(&self) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        self.current()
    }
    fn approval_context(&self) -> Option<Arc<approvals::ApprovalContext>> {
        None
    }
    fn command_guard<'a>(&'a self, stop: watch::Receiver<bool>) -> WriteLeaseFuture<'a> {
        self.core_write_guard(stop)
    }
    fn core_write_guard<'a>(&'a self, _cancel: watch::Receiver<bool>) -> WriteLeaseFuture<'a> {
        Box::pin(async { Ok(Box::new(()) as Box<dyn Send>) })
    }
    fn filter_core(&self, _name: &str, _args: &Value, value: Value) -> Result<Value> {
        Ok(value)
    }
    fn effective_policy(&self, base: &Arc<PathPolicy>) -> Arc<PathPolicy> {
        base.clone()
    }
    fn docs(&self, _role: CodemodeRole) -> Vec<super::declarations::ToolDoc> {
        Vec::new()
    }
    fn current(&self) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        Box::pin(async { true })
    }

    /// A committed transition can invalidate the grant that authorized it.
    /// A receipt acknowledges that transaction without admitting another call.
    fn committed_receipt(&self, _name: &str, _value: &Value) -> bool {
        false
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
    label: Option<String>,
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
    let root = data_root.canonicalize().map_err(err)?;
    if bin.starts_with(&root) {
        return Err("Refusing to run a Code Mode helper from Host data root".into());
    }
    for parent in bin.parent().into_iter().flat_map(Path::ancestors) {
        let m = std::fs::metadata(parent).map_err(err)?;
        if m.uid() != 0 && m.uid() != unsafe { libc::geteuid() }
            || m.mode() & 0o022 != 0 && !(m.uid() == 0 && m.mode() & 0o1000 != 0)
        {
            return Err("Untrusted helper parent directory".into());
        }
    }
    Ok(bin)
}
#[derive(Clone, Copy)]
struct ClockState {
    end: Instant,
    paused: Option<Instant>,
    waiters: usize,
}
struct Clock(watch::Sender<ClockState>);
impl Clock {
    fn new(end: Instant) -> Self {
        Self(
            watch::channel(ClockState {
                end,
                paused: None,
                waiters: 0,
            })
            .0,
        )
    }
    fn remaining(&self) -> Duration {
        let s = *self.0.borrow();
        s.end
            .saturating_duration_since(s.paused.unwrap_or_else(Instant::now))
    }
    async fn set_waiting(&self, pipe: &mpsc::Sender<HostToHelper>, waiting: bool) -> Result<()> {
        let permit = pipe.reserve().await.map_err(err)?;
        let mut permit = Some(permit);
        self.0.send_modify(|s| {
            if waiting {
                s.waiters += 1;
                if s.waiters == 1 {
                    s.paused = Some(Instant::now());
                    permit
                        .take()
                        .expect("reserved control frame")
                        .send(HostToHelper::PauseDeadline);
                }
            } else {
                s.waiters -= 1;
                if s.waiters == 0
                    && let Some(start) = s.paused.take()
                {
                    s.end += start.elapsed();
                    permit
                        .take()
                        .expect("reserved control frame")
                        .send(HostToHelper::ResumeDeadline);
                }
            }
        });
        Ok(())
    }
    async fn elapsed(&self) {
        let mut rx = self.0.subscribe();
        loop {
            let s = *rx.borrow_and_update();
            if s.paused.is_some() {
                let _ = rx.changed().await;
                continue;
            }
            tokio::select! {biased; _=rx.changed()=>(),_=sleep_until(s.end)=>{if self.remaining().is_zero(){return}}}
        }
    }
}
async fn interrupted(lease: Option<&Arc<Lease>>) {
    if let Some(l) = lease {
        stopping(&mut l.stop.subscribe()).await
    } else {
        std::future::pending::<()>().await
    }
}
#[derive(Clone)]
pub(in super::super) struct CommandScope {
    pub(in super::super) scope: Scope,
    pub(in super::super) conversation: String,
    pub(in super::super) turn: String,
    pub(in super::super) script: String,
    pub(in super::super) policy: Arc<PathPolicy>,
    pub(in super::super) remaining: Duration,
    pub(in super::super) ordinal: u32,
    pub(in super::super) bash: Option<bash::ApprovalTarget>,
    base: Arc<PathPolicy>,
    domain: Option<Arc<dyn DomainDispatcher>>,
    authority: Option<Arc<Lease>>,
    pub(in super::super) stop: watch::Receiver<bool>,
}
impl CommandScope {
    // Called under the command lease immediately before release of each bootstrap
    // (including a follow-up filter), and prior to returning replayed bytes.
    pub(in super::super) async fn check_bash(&self, args: &Value) -> super::Result<()> {
        let d = self.domain.as_ref().ok_or("No command grant")?;
        let a = self
            .authority
            .as_ref()
            .ok_or("No command approval authority")?;
        if *self.stop.borrow() {
            return Err("Grant revoked".into());
        }
        if !d.current().await {
            return Err("Grant revoked".into());
        }
        if !a.still_allowed().await {
            return Err("Permission mode changed".into());
        }
        let policy = d.effective_policy(&self.base);
        let current = bash::prepare(
            policy.clone(),
            self.scope,
            self.conversation.clone(),
            args.clone(),
        )
        .await?;
        if self.bash.as_ref() != Some(&current) {
            return Err(policy.bash_cwd_error(None).into());
        }
        Ok(())
    }
}

fn tool_error(e: ToolError) -> ToolOutcome {
    ToolOutcome::Err {
        code: e.0["code"].as_str().unwrap_or("tool_error").into(),
        message: e.0["message"]
            .as_str()
            .unwrap_or("Host binding rejected")
            .into(),
        details: Some(e.0),
    }
}

tokio::task_local! {pub(in super::super) static COMMAND_SCOPE: CommandScope;}
struct Run {
    previews: bool,
    trace: Option<crate::db::conversation_context::raw::Trace>,
    id: String,
    ctx: RunContext,
    start: Instant,
    clock: Clock,
    approval: Option<Arc<Lease>>,
    began_ms: u64,
    input: Input,
    catalog: CatalogMeta,
    domains: BTreeSet<String>,
    discovery: CodemodeRegistry,
}
impl Run {
    fn receipt(&self) -> receipts::NewRun<'_> {
        receipts::NewRun {
            script_id: &self.id,
            scope: self.ctx.scope,
            conversation_id: &self.ctx.conversation_id,
            turn_id: &self.ctx.turn_id,
            code: &self.input.code,
            started_ms: self.began_ms,
        }
    }

    async fn notify(&self, db: &mut SqliteConnection) -> Result<()> {
        let mut summary = receipts::run_summary(db, &self.id).await.map_err(err)?;
        summary.label.clone_from(&self.input.label);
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
    #[cfg(test)]
    pub(crate) async fn execute(
        &self,
        ctx: RunContext,
        args: Value,
        cancel: watch::Receiver<bool>,
    ) -> Result<SupervisorOutcome> {
        self.execute_traced(ctx, args, cancel, None, true, None)
            .await
    }
    pub(crate) async fn execute_traced(
        &self,
        ctx: RunContext,
        args: Value,
        cancel: watch::Receiver<bool>,
        trace: Option<crate::db::conversation_context::raw::Trace>,
        previews: bool,
        session: Option<&str>,
    ) -> Result<SupervisorOutcome> {
        let start = Instant::now();
        let mut input: Input = serde_json::from_value(args).map_err(err)?;
        input.label = input.label.take().and_then(|label| {
            let label = label.trim();
            (!label.is_empty()
                && label.chars().count() <= 96
                && !label.chars().any(char::is_control))
            .then(|| label.to_owned())
        });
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
                        | CodemodeRole::Assessment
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
        let authority = ctx.domain.as_ref().and_then(|d| d.approval_context());
        let core_tools = ctx
            .registry
            .visible(role)
            .filter(|t| !t.is_mcp && (t.name != "bash" || authority.is_some()))
            .collect::<Vec<_>>();
        for t in &core_tools {
            catalog.tools.push(t.name.clone());
            namespaces.extend(t.namespace.clone());
        }
        let mut domains = BTreeSet::new();
        let valid_seg = |s: &str| {
            !s.is_empty()
                && s.as_bytes()[0].is_ascii_lowercase()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        };
        let reserved_global = |s: &str| {
            matches!(
                s,
                "sakti_codemode"
                    | "codemode"
                    | "api"
                    | "text"
                    | "console"
                    | "store"
                    | "load"
                    | "exit"
                    | "tools"
                    | "then"
                    | "constructor"
                    | "prototype"
                    | "__proto__"
            )
        };
        let reserved_member =
            |s: &str| matches!(s, "then" | "constructor" | "prototype" | "__proto__");
        let valid_domain_name = |n: &str| {
            if n.is_empty() || n.len() > 64 {
                return false;
            }
            if let Some((group, member)) = n.split_once('.') {
                !member.contains('.')
                    && valid_seg(group)
                    && valid_seg(member)
                    && !reserved_global(group)
                    && !reserved_member(member)
            } else {
                valid_seg(n) && !reserved_global(n)
            }
        };
        if let Some(d) = &ctx.domain {
            for n in d.names(role) {
                if !valid_domain_name(&n)
                    || (n == "bash" && !caps.allow_bash)
                    || (matches!(
                        n.as_str(),
                        "subagent" | "subagent.run" | "delegate_subagent" | "provider.list"
                    ) && !caps.allow_subagents)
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
            tools: core_tools
                .into_iter()
                .map(|tool| (tool.name.clone(), tool.clone()))
                .collect(),
            namespaces: ctx.registry.namespaces.clone(),
            locks: Default::default(),
            edits: Default::default(),
            index_scope: ctx.registry.index_scope,
            multiple_projects: ctx.policy.projects.len() > 1,
        };
        if let Some(d) = &ctx.domain {
            let mut documented = BTreeSet::new();
            for doc in d.docs(role) {
                if !domains.contains(&doc.name)
                    || doc.is_mcp
                    || discovery.tools.contains_key(&doc.name)
                    || doc.namespace.as_deref() != doc.name.split_once('.').map(|(ns, _)| ns)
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
                documented.insert(doc.name.clone());
                discovery.tools.insert(doc.name.clone(), doc);
            }
            if documented != domains {
                return Err("missing domain declaration".into());
            }
        }
        catalog.namespaces.extend(namespaces);
        let id = Uuid::new_v4().to_string();
        let approval = if let Some(authority) = authority {
            Some(
                ApprovalBroker::register(
                    authority,
                    ctx.scope,
                    &ctx.conversation_id,
                    &ctx.turn_id,
                    &id,
                    ctx.events.clone(),
                    session,
                )
                .await?,
            )
        } else {
            None
        };
        let run = Arc::new(Run {
            trace,
            previews,
            id,
            approval,
            ctx,
            start,
            clock: Clock::new(start + Duration::from_millis(duration)),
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
            // A suspended Worker releases one logical scheduler slot. Do not let a
            // second helper for the same turn continue spending that slot.
            let acquire = async {
                let serial = match &run.approval {
                    Some(l) => Some(l.script_turn().await),
                    None => None,
                };
                let slot = if matches!(run.ctx.scope, Scope::Subagent) {
                    tokio::select! {
                        biased;
                        slot = SLOTS.acquire() => slot,
                        slot = CHILD_SLOT.acquire() => slot,
                    }
                } else {
                    SLOTS.acquire().await
                };
                (serial, slot.expect("static semaphore never closes"))
            };
            tokio::select! { biased;
                _ = interrupted(run.approval.as_ref()) => Err(FinishStatus::Aborted),
                _ = &mut dropped => Err(FinishStatus::Aborted),
                _ = stopping(&mut cancel) => Err(FinishStatus::Aborted),
                _ = run.clock.elapsed() => Err(FinishStatus::TimedOut),
                p = acquire => Ok(p),
            }
        };
        let root = self.0.root.clone();
        let r = run.clone();
        let initial = async move {
            let mut db = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Worker)
                .await
                .map_err(err)?;
            receipts::admit_run(&mut db, r.receipt())
                .await
                .map_err(err)?;
            r.notify(&mut db).await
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
            Ok(_permit) if run.clock.remaining().is_zero() => {
                terminal(FinishStatus::TimedOut, "Deadline expired before spawn")
            }
            Ok((_serial, permit)) => {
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
                    _ = interrupted(run.approval.as_ref()) => Some(FinishStatus::Aborted),
                    _ = &mut dropped => Some(FinishStatus::Aborted),
                    _ = stopping(&mut cancel) => Some(FinishStatus::Aborted),
                    _ = run.clock.elapsed() => Some(FinishStatus::TimedOut),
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
        finish(&root, &r, result).await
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
    let setup = async {
        let mut data = db::connect_sqlite(&inner.root.join("host.sqlite3"), db::Policy::Worker)
            .await
            .map_err(err)?;
        let store = receipts::load_store(&mut data, r.ctx.scope, &r.ctx.conversation_id)
            .await
            .map_err(err)?;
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
        Ok::<_, String>((cmd, scratch, store))
    };
    let Ok((cmd, _scratch, store)) = setup.await else {
        return failed("Could not prepare Code Mode helper");
    };
    if let Some(cause) = stop.borrow().clone() {
        return terminal(cause, "Stopped before spawn");
    }
    if r.clock.remaining().is_zero() {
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
                timeout_ms: ms(r.clock.remaining()).max(1),
                ..Default::default()
            },
        };
        let task = async {
            input.send(eval).await.map_err(err)?;
            calls.drive(&r, &input, frames, cap).await
        };
        let result = tokio::select! { biased;
            _ = interrupted(r.approval.as_ref()) => terminal(FinishStatus::Aborted,"Permission mode narrowed"),
            cause = stop.wait_for(Option::is_some) => terminal(cause.ok().and_then(|v|(*v).clone()).unwrap_or(FinishStatus::Aborted),"Host stopped the script"),
            _ = r.clock.elapsed() => terminal(FinishStatus::TimedOut,"Host wall-clock limit"),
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
    let drained = calls.drain(&r).await;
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
type Receipt<T> = (u64, tokio::task::JoinHandle<Result<T>>);

#[derive(Default)]
struct Calls {
    jobs: JoinSet<(u64, ToolOutcome)>,
    active: BTreeMap<u64, Pending>,
    seen: BTreeSet<u64>,
    child_waits: BTreeSet<u64>,
    // Keep the handle until commit is acknowledged. The stop branch can drop
    // drive while admission is waiting on SQLite.
    admission: Option<Receipt<Option<Pending>>>,
    settling: Option<Receipt<ToolActivity>>,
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
fn trace_result(r: &Run, id: u64, name: &str, out: &ToolOutcome) {
    if let Some(t) = &r.trace {
        match out {
            ToolOutcome::Ok { value } => t.record(
                "codemode",
                "host_to_codemode",
                "tool_result",
                name,
                Some(&r.id),
                Some(&json!(id)),
                value,
            ),
            ToolOutcome::Err { .. } => t.record(
                "codemode",
                "host_to_codemode",
                "tool_result",
                name,
                Some(&r.id),
                Some(&json!(id)),
                &json!(out),
            ),
        }
    }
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
                        if let Some(t)=&r.trace {t.record("codemode","codemode_to_host","tool_call","api",Some(&r.id),Some(&json!(call_id)),&json!(args));}
                        let mut discovery = r.discovery.clone();
                        let live_policy = r.ctx.domain.as_ref().map_or_else(||r.ctx.policy.clone(),|d| d.effective_policy(&r.ctx.policy));
                        discovery.project_examples(&live_policy);
                        let outcome = match discovery.handle_granted_api_call(r.ctx.policy.role,&args) {
                            Ok(text)=> DiscoveryOutcome::Ok{text}, Err(message)=>DiscoveryOutcome::Err{message}
                        };
                        if let Some(t)=&r.trace {t.record("codemode","host_to_codemode","tool_result","api",Some(&r.id),Some(&json!(call_id)),&json!(outcome));}
                        input.send(HostToHelper::DiscoveryResult{call_id,outcome}).await.map_err(err)?;
                    }
                    HelperToHost::ToolCall{call_id,name,args} => {
                        self.check_id(call_id)?;
                        if let Some(t)=&r.trace {t.record("codemode","codemode_to_host","tool_call",if r.catalog.tools.contains(&name){&name}else{"unavailable tool"},Some(&r.id),Some(&json!(call_id)),&args);}
                        if self.active.len() >= ipc::DEFAULT_MAX_CONCURRENT_CALLS {return Err("concurrent call limit".into());}
                        if !r.catalog.tools.contains(&name) {
                            let outcome=denied("Unavailable in this role");
                            let permit=input.reserve().await.map_err(err)?;
                            trace_result(r,call_id,"denied tool",&outcome);
                            permit.send(HostToHelper::ToolResult{call_id,outcome});
                            continue;
                        }
                        self.start(r,&name,&args,call_id);
                        let Some(ordinal) = self.complete_admission(r).await? else {
                            let outcome=denied("Turn activity limit reached");
                            let permit=input.reserve().await.map_err(err)?;
                            trace_result(r,call_id,"denied tool",&outcome);
                            permit.send(HostToHelper::ToolResult{call_id,outcome});
                            continue;
                        };
                        if name == "subagent.run" && args["background"] != true {
                            r.clock.set_waiting(input, true).await?;
                            self.child_waits.insert(call_id);
                        }
                        let r = r.clone();
                        let cap = cap.clone();
                        // Assign tickets at ordered IPC receipt, not first poll of a spawned task.
                        let ticket=r.approval.as_ref().filter(|_|approvals::mutation(&name)).map(|l|l.ticket());
                        let pipe=input.clone();
                        self.jobs.spawn(async move {
                            let outcome = CALL_ORDINAL.scope(ordinal,dispatch(&r,&name,args,cap,&pipe,ticket)).await;
                            (call_id,outcome)
                        });
                    }
                },
                job = self.jobs.join_next(), if !self.jobs.is_empty() => {
                    let (id,outcome) = job.ok_or("lost task")?.map_err(err)?;
                    let name=self.active.get(&id).and_then(|p|p.tool.name.clone());
                    self.settle(r,id,&outcome).await?;
                    if self.child_waits.remove(&id) {
                        r.clock.set_waiting(input, false).await?;
                    }
                    let permit=input.reserve().await.map_err(err)?;
                    trace_result(r,id,name.as_deref().unwrap_or("tool result"),&outcome);
                    permit.send(HostToHelper::ToolResult{call_id:id,outcome});
                }
            }
        }
    }

    fn start(&mut self, r: &Arc<Run>, name: &str, args: &Value, call_id: u64) {
        let ctx = &r.ctx;
        let kind = match name {
            "read" | "ls" | "web_fetch" | "verify.commit" | "verify.diff" | "skill.read"
            | "skill.list" => ToolKind::Read,
            "find" | "grep" | "codedb.context" | "codedb.symbol" | "codedb.explain"
            | "codedb.callers" | "codedb.callpath" | "codedb.outline" => ToolKind::Search,
            "edit" | "hashline_edit" | "apply_patch" => ToolKind::Edit,
            "write" => ToolKind::Write,
            "bash" | "script.manage" => ToolKind::Command,
            _ => ToolKind::Other,
        };
        let path = approvals::target_label(name, args).map(|s| clipped(&s, 256));
        // Bash receives a live resolved project after validation, not a guessed
        // turn-start project (Leader takeover can change it within this script).
        let project = if name == "bash" {
            None
        } else {
            args["project"]
                .as_str()
                .map(|s| clipped(s, 128))
                .or_else(|| {
                    if let [p] = ctx.policy.projects.as_slice() {
                        Some(p.project_id.clone())
                    } else {
                        None
                    }
                })
        };
        let group = self.active.values().next().map(|p| {
            p.tool
                .parallel_group
                .clone()
                .unwrap_or_else(|| format!("{}:{call_id}", r.id))
        });
        let group_members: Vec<_> = self
            .active
            .values()
            .filter(|p| p.tool.parallel_group.is_none())
            .map(|p| p.tool.ordinal)
            .collect();
        let r = r.clone();
        let name = name.to_owned();
        let task = tokio::spawn(async move {
            let ctx = &r.ctx;
            let ordinal = db::write_sqlite(
                &ctx.policy.host_data_dir.join("host.sqlite3"),
                db::Policy::Worker,
                async |tx| {
                    let ordinal = activity::start_child(
                        tx,
                        ctx.scope,
                        &ctx.turn_id,
                        &name,
                        activity::now(),
                        activity::ChildCallMeta {
                            kind: kind.clone(),
                            path: path.as_deref(),
                            parent_script_id: Some(&r.id),
                            project: project.as_deref(),
                            target_summary: Some(&name),
                            detail_preview: None,
                            parallel_group: group.as_deref(),
                        },
                    )
                    .await?;
                    if let (Some(_), Some(group)) = (ordinal, &group) {
                        for ordinal in group_members {
                            queries::set_parallel_group::Query {
                                scope: ctx.scope.key(),
                                turn_id: &ctx.turn_id,
                                ordinal: i64::from(ordinal),
                                script_id: &r.id,
                                parallel_group: Some(group),
                            }
                            .run(&mut *tx)
                            .await?;
                        }
                    }
                    Ok(ordinal)
                },
            )
            .await
            .map_err(err)?;
            Ok(ordinal.map(|ordinal| Pending {
                started: Instant::now(),
                tool: ToolActivity {
                    ordinal,
                    kind,
                    name: Some(name.clone()),
                    path,
                    status: ToolStatus::Running,
                    explore_run: None,
                    parent_script_id: Some(r.id.clone()),
                    project,
                    target_summary: Some(name),
                    detail_preview: None,
                    duration_ms: None,
                    parallel_group: group,
                },
            }))
        });
        self.admission = Some((call_id, task));
    }

    async fn complete_admission(&mut self, r: &Run) -> Result<Option<u32>> {
        let Some((id, task)) = self.admission.as_mut() else {
            return Ok(None);
        };
        let id = *id;
        let pending = task.await;
        self.admission = None;
        let Some(pending) = pending.map_err(err)?? else {
            return Ok(None);
        };
        if let Some(group) = &pending.tool.parallel_group {
            for p in self
                .active
                .values_mut()
                .filter(|p| p.tool.parallel_group.is_none())
            {
                p.tool.parallel_group = Some(group.clone());
            }
        }
        let ordinal = pending.tool.ordinal;
        r.ctx.events.on_tool_started(pending.tool.clone());
        self.active.insert(id, pending);
        Ok(Some(ordinal))
    }

    async fn settle(&mut self, r: &Run, id: u64, out: &ToolOutcome) -> Result<()> {
        let p = self.active.get(&id).ok_or("unrecognized call settlement")?;
        let elapsed = ms(p.started.elapsed());
        let mut tool = p.tool.clone();
        let (failed, preview) = match out {
            ToolOutcome::Ok { value } => (
                false,
                r.previews.then(|| {
                    crate::db::conversation_context::raw::preview(
                        value,
                        &r.ctx.policy.host_data_dir,
                        false,
                    )
                }),
            ),
            ToolOutcome::Err { message, .. } => (
                true,
                r.previews.then(|| {
                    crate::db::conversation_context::raw::text_preview(
                        message,
                        &r.ctx.policy.host_data_dir,
                    )
                }),
            ),
        };
        let scope = r.ctx.scope;
        let turn = r.ctx.turn_id.clone();
        let script = r.id.clone();
        let file = r.ctx.policy.host_data_dir.join("host.sqlite3");
        self.settling = Some((
            id,
            tokio::spawn(async move {
                let mut db = db::connect_sqlite(&file, db::Policy::Worker)
                    .await
                    .map_err(err)?;
                // Preserve the durable output ID even if cancellation replaced the tool result.
                let preview = if tool.name.as_deref() == Some("bash") {
                    let saved = queries::get_bash_call::Query {
                        scope: scope.key(),
                        turn_id: &turn,
                        ordinal: i64::from(tool.ordinal),
                        script_id: &script,
                    }
                    .run(&mut db)
                    .await
                    .map_err(err)?
                    .ok_or("Missing Bash receipt")?;
                    tool.project = saved.project;
                    tool.path = saved.path;
                    match saved.detail_preview.filter(|detail| {
                        detail
                            .strip_prefix("Output ID: ")
                            .is_some_and(crate::db::codemode::bash_output::valid_id)
                    }) {
                        Some(receipt) => Some(match preview {
                            Some(detail) => format!("{receipt}\n{detail}"),
                            None => receipt,
                        }),
                        None => preview,
                    }
                } else {
                    preview
                };
                activity::settle_child(
                    &mut db,
                    scope,
                    &turn,
                    tool.ordinal,
                    failed,
                    elapsed,
                    preview.as_deref(),
                )
                .await
                .map_err(err)?;
                tool.status = if failed {
                    ToolStatus::Failed
                } else {
                    ToolStatus::Completed
                };
                tool.duration_ms = Some(elapsed);
                tool.detail_preview = preview;
                Ok(tool)
            }),
        ));
        self.complete_settlement(r).await
    }

    async fn complete_settlement(&mut self, r: &Run) -> Result<()> {
        let Some((id, task)) = self.settling.as_mut() else {
            return Ok(());
        };
        let id = *id;
        let finished = task.await;
        self.settling = None;
        r.ctx.events.on_tool_finished(finished.map_err(err)??);
        self.active.remove(&id);
        Ok(())
    }

    async fn drain(&mut self, r: &Run) -> Result<()> {
        let mut error = self.complete_admission(r).await.err();
        if let Err(e) = self.complete_settlement(r).await {
            error = Some(e);
        }
        while let Some(job) = self.jobs.join_next().await {
            if let Ok((id, outcome)) = job {
                if let Some(t) = &r.trace {
                    t.record(
                        "codemode",
                        "host_to_codemode",
                        "runtime_event",
                        "Host settled after helper stopped",
                        Some(&r.id),
                        Some(&json!(id)),
                        &json!({"helper_reply_sent":false,"outcome":outcome}),
                    );
                }
                if let Err(e) = self.settle(r, id, &outcome).await {
                    error = Some(e);
                }
            }
        }
        for id in self.active.keys().copied().collect::<Vec<_>>() {
            if let Some(t) = &r.trace {
                t.record(
                    "codemode",
                    "host_to_codemode",
                    "runtime_event",
                    "Host interrupted pending call",
                    Some(&r.id),
                    Some(&json!(id)),
                    &json!({"helper_reply_sent":false,"status":"interrupted"}),
                );
            }
            if let Err(e) = self.settle(r, id, &denied("Script stopped")).await {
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
    pipe: &mpsc::Sender<HostToHelper>,
    ticket: Option<Ticket>,
) -> ToolOutcome {
    if *stop.borrow() || r.clock.remaining().is_zero() {
        return denied("Script stopped");
    }
    if let Some(domain) = &r.ctx.domain
        && !domain.current().await
    {
        return denied("Grant revoked");
    }
    if name != "bash"
        && approvals::mutation(name)
        && [
            "project",
            "cwd",
            "path",
            "from",
            "to",
            "script_id",
            "action",
        ]
        .iter()
        .any(|k| {
            args.get(*k).is_some_and(|v| {
                v.as_str()
                    .is_none_or(|s| s.len() > 4096 || s.chars().any(char::is_control))
            })
        })
    {
        return denied("Invalid or oversized approval target");
    }
    let mut ticket = ticket;
    if let Some(t) = ticket.as_mut() {
        tokio::select! {biased;_=stopping(&mut stop)=>return denied("Script stopped"),_=interrupted(r.approval.as_ref())=>return denied("Grant revoked"),_=t.ready()=>()}
    }
    // Not a filesystem or Mission lock. Drain other executing Host calls before
    // releasing this turn's scheduler slot. Concurrent read-only tools still share.
    let _execution = if let Some(lease) = &r.approval {
        tokio::select! {biased;_=stopping(&mut stop)=>return denied("Script stopped"),_=interrupted(Some(lease))=>return denied("Grant revoked"),g=lease.quiesce(ticket.is_some() && lease.will_pause(name))=>Some(g)}
    } else {
        None
    };
    let effective_policy = r.ctx.domain.as_ref().map_or_else(
        || r.ctx.policy.clone(),
        |d| d.effective_policy(&r.ctx.policy),
    );
    let bash_target = if name == "bash" {
        if r.approval.is_none() || r.ctx.domain.is_none() {
            return denied("No command grant");
        }
        match bash::prepare(
            effective_policy.clone(),
            r.ctx.scope,
            r.ctx.conversation_id.clone(),
            args.clone(),
        )
        .await
        {
            Ok(t) => Some(t),
            Err(e) => return tool_error(e),
        }
    } else {
        None
    };
    if let (Some(lease), Some(_ticket)) = (&r.approval, ticket) {
        loop {
            if let (Some(approved), Some(d)) = (&bash_target, &r.ctx.domain) {
                let live = d.effective_policy(&r.ctx.policy);
                match bash::prepare(
                    live.clone(),
                    r.ctx.scope,
                    r.ctx.conversation_id.clone(),
                    args.clone(),
                )
                .await
                {
                    Ok(current) if &current == approved => (),
                    Ok(_) => return tool_error(live.bash_cwd_error(None).into()),
                    Err(e) => return tool_error(e),
                }
            }
            let line = (r.input.code.lines().count() == 1).then_some(1);
            let mut display = args.clone();
            if name != "bash"
                && let Some(o) = display.as_object_mut()
                && !o.contains_key("project")
                && let [p] = effective_policy.projects.as_slice()
            {
                o.insert("project".into(), Value::String(p.project_id.clone()));
            }
            let offer = lease
                .offer(
                    name,
                    (&display, bash_target.as_ref()),
                    line,
                    CALL_ORDINAL.with(|o| *o),
                    stop.clone(),
                )
                .await;
            let mut wait = match offer {
                Ok(Some(w)) => w,
                Ok(None) => break,
                Err(e) => {
                    lease.stop.send_replace(true);
                    return denied(&e);
                }
            };
            if r.clock.set_waiting(pipe, true).await.is_err() {
                lease.stop.send_replace(true);
                wait.retire().await;
                return denied("Helper unavailable");
            }
            if let Some(slots) = &lease.ctx.slot_releaser {
                slots.release_for_approval().await;
            }
            let decision = tokio::select! {biased;_=stopping(&mut stop)=>DecisionResult::Stopped,
            _=interrupted(Some(lease))=>DecisionResult::Stopped,v=&mut wait.rx=>v.unwrap_or(DecisionResult::Stopped)};
            let stopped = matches!(decision, DecisionResult::Stopped);
            // Revoke the VM first. Its cleanup owner kills the child independently
            // of this call's drain. If the *provider* still lives (e.g. an
            // unawaited JS promise), do not return its tool result until it has
            // capacity again. SlotReleaser observes the parent Worker stop signal.
            if stopped {
                lease.stop.send_replace(true);
            }
            wait.retire().await;
            if let Some(slots) = &lease.ctx.slot_releaser
                && slots.reacquire_after_approval().await.is_err()
            {
                lease.stop.send_replace(true);
                return denied("Scheduler lease lost");
            }
            if stopped || *stop.borrow() || *lease.stop.borrow() {
                return denied("Script interrupted");
            }
            if r.clock.set_waiting(pipe, false).await.is_err() {
                lease.stop.send_replace(true);
                return denied("Helper unavailable");
            }
            match decision {
                DecisionResult::Allow => break,
                DecisionResult::Deny(note) => {
                    return ToolOutcome::Err {
                        code: "PermissionDenied".into(),
                        message: note.clone().unwrap_or_else(|| "Permission denied".into()),
                        details: if name == "bash"
                            && let Some(id) = args["id"].as_str()
                        {
                            Some(json!({"output_id":id, "note":note}))
                        } else {
                            note.map(|n| json!({"note":n}))
                        },
                    };
                }
                DecisionResult::Recheck => continue,
                DecisionResult::Stopped => unreachable!(),
            }
        }
    }
    let command = matches!(name, "bash" | "script.manage");
    if command && r.approval.is_none() {
        return denied("No command approval authority");
    }
    if *stop.borrow() || r.approval.as_ref().is_some_and(|l| *l.stop.borrow()) {
        return denied("Script stopped");
    }
    let command_guard = if command {
        let Some(d) = &r.ctx.domain else {
            return denied("No command grant");
        };
        match d.command_guard(stop.clone()).await {
            Ok(lease) => Some(lease),
            Err(e) => return denied(&e),
        }
    } else {
        None
    };
    if *stop.borrow() || r.approval.as_ref().is_some_and(|l| *l.stop.borrow()) {
        return denied("Script stopped");
    }
    if let Some(d) = &r.ctx.domain
        && !d.current().await
    {
        return denied("Grant revoked");
    }
    if approvals::mutation(name)
        && let Some(lease) = &r.approval
        && !lease.still_allowed().await
    {
        lease.stop.send_replace(true);
        return denied("Permission mode changed");
    }
    let command_scope = CommandScope {
        scope: r.ctx.scope,
        conversation: r.ctx.conversation_id.clone(),
        turn: r.ctx.turn_id.clone(),
        script: r.id.clone(),
        policy: effective_policy.clone(),
        remaining: r.clock.remaining(),
        ordinal: CALL_ORDINAL.with(|o| *o),
        bash: bash_target,
        base: r.ctx.policy.clone(),
        domain: r.ctx.domain.clone(),
        authority: r.approval.clone(),
        stop: stop.clone(),
    };
    if let Some(t) = &command_scope.bash {
        if let Err(e) = command_scope.check_bash(&args).await {
            return tool_error(e);
        }
        let (root, scope, turn, ordinal, script, project, cwd) = (
            effective_policy.host_data_dir.clone(),
            r.ctx.scope,
            r.ctx.turn_id.clone(),
            command_scope.ordinal,
            r.id.clone(),
            t.project_id.clone(),
            t.alias.clone(),
        );
        let recorded = async {
            let mut db = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Worker).await?;
            queries::set_bash_call_target::Query {
                project: Some(&project),
                path: Some(&cwd),
                scope: scope.key(),
                turn_id: &turn,
                ordinal: i64::from(ordinal),
                script_id: &script,
            }
            .run(&mut db)
            .await
        }
        .await;
        if !matches!(recorded, Ok(1)) {
            return denied("Bash tool activity no longer current");
        }
    }
    if let Ok(ordinal) = CALL_ORDINAL.try_with(|ordinal| *ordinal) {
        r.ctx.events.on_tool_dispatched(ordinal);
    }
    if r.domains.contains(name) {
        let Some(d) = &r.ctx.domain else {
            return denied("Missing domain grant");
        };
        let cancel = stop.clone();
        if name == "script.manage" {
            // Do not detach an admitted restart. Keep the Mission lock until the
            // script manager has actually finished admission or observed cancel.
            let _guard = command_guard;
            let v = COMMAND_SCOPE
                .scope(
                    command_scope,
                    PARENT_CONVERSATION.scope(
                        r.ctx.conversation_id.clone(),
                        PARENT_DOMAIN
                            .scope(d.clone(), d.dispatch(r.ctx.policy.role, name, args, cancel)),
                    ),
                )
                .await;
            return match v {
                Ok(value) if !*stop.borrow() && d.current().await => ToolOutcome::Ok { value },
                Ok(_) => denied("Grant revoked"),
                Err(e) => denied(&e),
            };
        }
        return tokio::select! {biased;
            _ = stopping(&mut stop) => denied("Script stopped"),
            v = PARENT_CONVERSATION.scope(r.ctx.conversation_id.clone(), PARENT_DOMAIN.scope(d.clone(),d.dispatch(r.ctx.policy.role,name,args,cancel))) => match v {
                Ok(value) if (d.committed_receipt(name, &value) || d.current().await) && !*stop.borrow()=>ToolOutcome::Ok{value},
                Ok(_)=>denied("Grant revoked"),Err(e)=>denied(&e)
            }
        };
    }
    let guard = if command {
        command_guard
    } else if matches!(name, "edit" | "hashline_edit" | "apply_patch" | "write")
        && let Some(d) = &r.ctx.domain
    {
        match d.core_write_guard(stop.clone()).await {
            Ok(guard) => Some(guard),
            Err(e) => return denied(&e),
        }
    } else {
        None
    };
    let allowed = match &r.approval {
        Some(lease) if approvals::mutation(name) && !*stop.borrow() => lease.still_allowed().await,
        _ => true,
    };
    if *stop.borrow() || !allowed {
        if let Some(l) = &r.approval {
            l.stop.send_replace(true);
        }
        return denied("Grant revoked");
    }
    match COMMAND_SCOPE
        .scope(
            command_scope,
            r.ctx.registry.execute_core_leased(
                &effective_policy,
                name,
                args.clone(),
                &Index(r.ctx.index.clone()),
                stop,
                guard,
            ),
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

async fn finish(root: &Path, r: &Run, result: ExecutionResult) -> Result<SupervisorOutcome> {
    let publish = async |result: &ExecutionResult| -> Result<SupervisorOutcome> {
        let mut db = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Worker)
            .await
            .map_err(err)?;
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
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(err)?;
        // Apply and validate the delta BEFORE publishing an overflow file; the whole
        // transaction rolls back on any failure, including an already-settled run.
        if status == Status::Completed
            && let Some(delta) = &result.store_writes
        {
            let bytes = receipts::apply_store_delta(
                &mut tx,
                r.ctx.scope,
                &r.ctx.conversation_id,
                &delta.set,
                &delta.delete,
                now,
            )
            .await
            .map_err(err)?;
            if bytes > ipc::DEFAULT_MAX_STORE_TOTAL_BYTES as i64 {
                return Err("Conversation store limit reached".into());
            }
        }
        let staged = if let Some(full) = formatted.overflow_full_text.take() {
            let id = Uuid::new_v4().to_string();
            let file = receipts::stage_overflow(
                &mut tx,
                root,
                receipts::OverflowOwner {
                    scope: r.ctx.scope,
                    conversation_id: &r.ctx.conversation_id,
                    turn_id: &r.ctx.turn_id,
                    script_id: &r.id,
                },
                &id,
                full.into_bytes(),
                now,
            )
            .await?;
            formatted = render(Some(&id));
            Some((id, file))
        } else {
            None
        };
        let console_preview = (!console.is_empty()).then(|| clipped(&console.join("\n"), 4096));
        let value_preview = result.items.last().map(|s| clipped(s, 4096));
        if !receipts::settle_run(
            &mut tx,
            &r.id,
            receipts::RunOutcome {
                status,
                console_output: console_preview.as_deref(),
                return_preview: value_preview.as_deref(),
                error_message: error.map(|e| e.message.as_str()),
                error_line: error.and_then(|e| e.line).filter(|n| *n > 0),
                overflow_artifact_id: staged.as_ref().map(|(id, _)| id.as_str()),
                ended_ms: now,
            },
        )
        .await
        .map_err(err)?
        {
            return Err("Script already terminal".into());
        }
        tx.commit().await.map_err(err)?;
        let artifact = staged.map(|(id, file)| {
            file.keep();
            id
        });
        Ok(SupervisorOutcome {
            script_id: r.id.clone(),
            status,
            model_text: formatted.text,
            truncated: formatted.truncated,
            overflow_artifact_id: artifact,
            duration_ms: ms(elapsed),
        })
    };
    let output = match publish(&result).await {
        Ok(output) => output,
        Err(_) => {
            publish(&terminal(
                FinishStatus::Failed,
                "Could not publish script outcome",
            ))
            .await?
        }
    };
    let mut db = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Worker)
        .await
        .map_err(err)?;
    r.notify(&mut db).await?;
    Ok(output)
}
