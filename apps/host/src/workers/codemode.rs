//! One live Worker operation and an explicit set of assigned checkouts.
use sakti_runtime_contract::prompts::tools as tool_prompts;
#[path = "codemode/checkpoint.rs"]
pub(crate) mod checkpoint;
use crate::{
    builds::git,
    db::{self, activity::Scope},
    harnesses::{
        self, Harnesses, WorkerSignal,
        toolkits::{
            self,
            codemode::{
                CodemodeRegistry,
                approvals::{ApprovalBroker, ApprovalContext, SlotReleaser},
                catalog::{self, documented, object},
                declarations::ToolDoc,
                paths::{PathPolicy, ProjectMount},
                port::{self, CodemodePortConfig},
                roles::CodemodeRole,
                supervisor::{DomainDispatcher, Supervisor, SupervisorEvents, WriteLeaseFuture},
            },
        },
    },
    worker_execution::{SlotController, WorkerEvent, WorkerPort, WorkerRun, WorkerSlot, activity},
    worker_runtime_contract::{Enforcement, Mode, ModeCapability, ProviderCapability, Resume},
};
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_protocol::{ToolActivity, ToolStatus};
use sakti_runtime_contract::{
    DispatchState, RunErrorCode as E, RunEvent, RunFailure, RunPurpose, RunRequest,
};
use serde_json::{Value, json};
use std::{
    fs,
    future::Future,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, OnceLock},
};
use tokio::sync::{Mutex, mpsc, oneshot, watch};
type Reply<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub(crate) fn capabilities(h: &Harnesses, id: &str) -> ProviderCapability {
    let ok = harnesses::roles::codemode_ready(id).is_ok();
    let ready = ok && harnesses::roles::worker_available(h, id);
    let modes = if ok {
        [Mode::AskForApproval, Mode::AcceptEdits, Mode::FullAccess]
            .into_iter()
            .map(|mode| ModeCapability {
                mode,
                enforcement: Enforcement::HostBridge,
                restart_on_change: true,
                pending_action_resume: if mode == Mode::FullAccess {
                    Resume::NoPendingAction
                } else {
                    Resume::RequiresFreshApproval
                },
            })
            .collect()
    } else {
        vec![]
    };
    ProviderCapability {
        agent_id: id.to_owned(),
        ready,
        modes,
        blocker: if !ok {
            Some("policy_unsupported".into())
        } else if !ready {
            Some("runtime_unavailable".into())
        } else {
            None
        },
    }
}

struct PrivateDir(PathBuf, String);
impl Drop for PrivateDir {
    fn drop(&mut self) {
        if git::exact(&self.0).is_ok() && git::stamp(&self.0).ok().as_ref() == Some(&self.1) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

struct Pause {
    slot: Arc<WorkerSlot>,
    stop: watch::Receiver<bool>,
}
impl SlotReleaser for Pause {
    fn release_for_approval(&self) -> Reply<'_, ()> {
        Box::pin(async { self.slot.release() })
    }
    fn reacquire_after_approval(&self) -> Reply<'_, Result<(), String>> {
        Box::pin(self.slot.reacquire(self.stop.clone()))
    }
}

struct Events {
    id: String,
    op: String,
    events: mpsc::Sender<WorkerEvent>,
}
impl SupervisorEvents for Events {
    fn on_tool_started(&self, tool: ToolActivity) {
        // The supervisor receipt is authoritative. Do not block its progress on an optional view.
        let _ = self
            .events
            .try_send(WorkerEvent::Activity(activity::Event::Start {
                ordinal: tool.ordinal,
                kind: tool.kind,
                path: tool.path.as_deref().and_then(|p| {
                    activity::relative_path(p, std::path::Path::new("/__not_external__"))
                }),
            }));
    }
    fn on_tool_finished(&self, tool: ToolActivity) {
        let _ = self
            .events
            .try_send(WorkerEvent::Activity(activity::Event::End {
                ordinal: tool.ordinal,
                failed: !matches!(tool.status, ToolStatus::Completed),
            }));
    }
}

// Capture the linked worktree's ordinary Git indirection and symbolic branch.
struct Binding {
    admin: PathBuf,
    admin_stamp: String,
    common: PathBuf,
    common_stamp: String,
}
impl Binding {
    fn worker_branch(run: &WorkerRun) -> String {
        if run.mission_workspace() {
            return format!(
                "sakti/m/{}/{}",
                run.build.mission_id, run.attempt.project_id
            );
        }
        format!(
            "sakti/w/{}/{}",
            run.build.mission_id, run.attempt.attempt_id
        )
    }

    fn line(path: &std::path::Path) -> Option<String> {
        use std::{io::Read, os::unix::fs::OpenOptionsExt};
        let handle = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .ok()?;
        let meta = handle.metadata().ok()?;
        if !meta.is_file() || meta.len() > 8192 {
            return None;
        }
        let mut s = String::new();
        handle.take(8193).read_to_string(&mut s).ok()?;
        if s.len() > 8192 {
            return None;
        }
        Some(s.strip_suffix('\n').unwrap_or(&s).to_owned())
    }
    fn path(parent: &std::path::Path, raw: &str) -> Option<PathBuf> {
        if raw.is_empty() || raw.chars().any(char::is_control) {
            return None;
        }
        parent.join(raw).canonicalize().ok()
    }
    fn capture(cwd: &Path, branch: &str, common: PathBuf) -> Option<Self> {
        git::exact(&common).ok()?;
        let pointer = Self::line(&cwd.join(".git"))?;
        let admin = Self::path(cwd, pointer.strip_prefix("gitdir: ")?)?;
        if admin.parent() != Some(common.join("worktrees").as_path()) {
            return None;
        }
        let this = Self {
            admin_stamp: git::stamp(&admin).ok()?,
            common_stamp: git::stamp(&common).ok()?,
            admin,
            common,
        };
        this.current(cwd, branch).then_some(this)
    }
    fn current(&self, cwd: &Path, branch: &str) -> bool {
        let branch = format!("ref: refs/heads/{branch}");
        let forward = Self::line(&cwd.join(".git"))
            .and_then(|p| Self::path(cwd, p.strip_prefix("gitdir: ")?));
        let back = Self::line(&self.admin.join("gitdir")).and_then(|p| Self::path(&self.admin, &p));
        let common =
            Self::line(&self.admin.join("commondir")).and_then(|p| Self::path(&self.admin, &p));
        forward.as_ref() == Some(&self.admin)
            && back == Some(cwd.join(".git"))
            && common.as_ref() == Some(&self.common)
            && git::stamp(&self.admin).ok().as_ref() == Some(&self.admin_stamp)
            && git::stamp(&self.common).ok().as_ref() == Some(&self.common_stamp)
            && Self::line(&self.admin.join("HEAD")).as_deref() == Some(branch.as_str())
    }
}

struct WorkerDispatcher {
    run: WorkerRun,
    stamp: String,
    binding: Binding,
    companion_mounts: Vec<BuilderMount>,
    approved: Arc<ApprovalContext>,
    completed: OnceLock<String>,
    write_lock: Arc<Mutex<()>>,
}

struct BuilderMount {
    mount: ProjectMount,
    stamp: String,
    branch: String,
    binding: Binding,
}

impl BuilderMount {
    fn current(&self) -> bool {
        let path = &self.mount.worktree_root;
        git::exact(path).is_ok()
            && git::stamp(path).ok().as_ref() == Some(&self.stamp)
            && self.binding.current(path, &self.branch)
    }
}

async fn builder_mounts(
    db: &mut SqliteConnection,
    run: &WorkerRun,
) -> Result<Vec<BuilderMount>, E> {
    if !run
        .is_sequential_builder(db)
        .await
        .map_err(|_| E::Unavailable)?
    {
        return Ok(Vec::new());
    }
    let rows: Vec<(String, String, String, String, String, String)> = sqlx::query_as(
        "SELECT a.project_id,p.name,m.path,m.directory_id,m.branch,p.common_dir
         FROM mission_members a JOIN projects p USING(project_id)
         LEFT JOIN build_members m ON m.build_id=? AND m.project_id=a.project_id AND m.state='ready'
         WHERE a.mission_id=? AND a.project_id<>? ORDER BY a.ordinal",
    )
    .bind(&run.build.build_id)
    .bind(&run.build.mission_id)
    .bind(&run.attempt.project_id)
    .fetch_all(db)
    .await
    .map_err(|_| E::PolicyUnsupported)?;
    rows.into_iter()
        .map(|(project_id, name, path, stamp, branch, common)| {
            let path = PathBuf::from(path);
            let expected = run
                .data_root
                .join("missions")
                .join(&run.build.mission_id)
                .join("worktrees")
                .join(&project_id);
            if path != expected
                || branch != format!("sakti/m/{}/{}", run.build.mission_id, project_id)
            {
                return Err(E::PolicyUnsupported);
            }
            let binding =
                Binding::capture(&path, &branch, common.into()).ok_or(E::PolicyUnsupported)?;
            let companion = BuilderMount {
                mount: ProjectMount {
                    project_id,
                    name,
                    worktree_root: path,
                    pinned_commit: None,
                },
                stamp,
                branch,
                binding,
            };
            companion
                .current()
                .then_some(companion)
                .ok_or(E::PolicyUnsupported)
        })
        .collect()
}
struct TxError(String);
impl From<sqlx::Error> for TxError {
    fn from(_: sqlx::Error) -> Self {
        Self("Worker store busy".into())
    }
}

const LIVE_DISPATCH_SQL: &str =
    "SELECT EXISTS(SELECT 1 FROM worker_runs r JOIN worker_control k USING(attempt_id)
      JOIN lifecycle_current_workers x USING(attempt_id) JOIN lifecycle_worker_attempts a USING(attempt_id,build_id,slice_id,project_id)
      JOIN lifecycle_state s USING(build_id) JOIN build_authorizations b USING(build_id)
      LEFT JOIN worker_operation_models m ON m.operation_id=r.operation_id
      WHERE r.operation_id=?1 AND r.attempt_id=?2 AND x.build_id=?3 AND b.mission_id=?4 AND x.project_id=?5 AND x.slice_id=?6
      AND a.state='running' AND r.generation=a.version AND r.reaped=0 AND r.dispatch=?9
      AND k.intent IS NULL AND s.phase='build' AND ?10 AND coalesce(m.selection,k.selection_json)=?7
      AND CASE coalesce((SELECT mode FROM worker_modes WHERE build_id=x.build_id),'full_access')
          WHEN 'full_access' THEN 2 WHEN 'accept_edits' THEN 1 WHEN 'ask_for_approval' THEN 0 ELSE -1 END >= ?8)";

fn mode_rank(mode: crate::lifecycle_contract::PermissionMode) -> i64 {
    match mode {
        crate::lifecycle_contract::PermissionMode::FullAccess => 2,
        crate::lifecycle_contract::PermissionMode::AcceptEdits => 1,
        crate::lifecycle_contract::PermissionMode::AskForApproval => 0,
    }
}

impl WorkerDispatcher {
    async fn valid(&self) -> bool {
        self.valid_dispatch("dispatched").await
    }

    async fn valid_dispatch(&self, dispatch: &str) -> bool {
        let Ok(mut conn) =
            db::connect_sqlite(&self.run.data_root.join("host.sqlite3"), db::Policy::Worker).await
        else {
            return false;
        };
        let Ok(mut tx) = conn.begin().await else {
            return false;
        };
        let ok = live_dispatch_sqlx(&mut tx, &self.run, dispatch)
            .await
            .unwrap_or(false);
        let _ = tx.commit().await;
        ok && git::exact(&self.run.cwd).is_ok()
            && git::stamp(&self.run.cwd).ok().as_ref() == Some(&self.stamp)
            && self
                .binding
                .current(&self.run.cwd, &Binding::worker_branch(&self.run))
            && self.companion_mounts.iter().all(BuilderMount::current)
    }
}

async fn dispatch_phase_sqlx(c: &mut SqliteConnection, r: &WorkerRun) -> sqlx::Result<bool> {
    crate::worker_execution::workspace::dispatch_phase_sqlx(c, r).await
}

async fn live_sqlx(c: &mut SqliteConnection, r: &WorkerRun) -> sqlx::Result<bool> {
    live_dispatch_sqlx(c, r, "dispatched").await
}

async fn live_dispatch_sqlx(
    c: &mut SqliteConnection,
    r: &WorkerRun,
    dispatch: &str,
) -> sqlx::Result<bool> {
    let phase_allowed = dispatch_phase_sqlx(&mut *c, r).await?;
    let selection = serde_json::to_string(&r.selection)
        .map_err(|_| sqlx::Error::Protocol("invalid selection".into()))?;
    sqlx::query_scalar(LIVE_DISPATCH_SQL)
        .bind(&r.operation_id)
        .bind(&r.attempt.attempt_id)
        .bind(&r.build.build_id)
        .bind(&r.build.mission_id)
        .bind(&r.attempt.project_id)
        .bind(&r.slice.id)
        .bind(selection)
        .bind(mode_rank(r.permission_mode))
        .bind(dispatch)
        .bind(phase_allowed)
        .fetch_one(c)
        .await
}

fn field<'a>(a: &'a Value, k: &str, max: usize) -> Result<&'a str, String> {
    a[k].as_str()
        .filter(|v| !v.trim().is_empty() && v.len() <= max && !v.contains('\0'))
        .ok_or_else(|| format!("Invalid {k}"))
}
fn exact(a: &Value, keys: &[&str]) -> bool {
    a.as_object()
        .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}
impl DomainDispatcher for WorkerDispatcher {
    fn admission_current(&self) -> Reply<'_, bool> {
        Box::pin(async { self.valid_dispatch("unknown").await })
    }
    fn approval_context(&self) -> Option<Arc<ApprovalContext>> {
        Some(self.approved.clone())
    }
    fn current(&self) -> Reply<'_, bool> {
        Box::pin(async { self.valid().await })
    }
    fn core_write_guard<'a>(&'a self, mut cancel: watch::Receiver<bool>) -> WriteLeaseFuture<'a> {
        Box::pin(async move {
            let guard = tokio::select! {biased; _=cancel.wait_for(|v|*v)=>return Err("Worker stopped".into()),g=self.write_lock.clone().lock_owned()=>g};
            if !self.valid().await || self.completed.get().is_some() {
                return Err("Worker grant closed".into());
            }
            Ok(Box::new(guard) as Box<dyn Send>)
        })
    }
    fn names(&self, _: CodemodeRole) -> Vec<String> {
        [
            "skill.read",
            "skill.list",
            "worker.update_todos",
            "worker.message_leader",
            "script.manage",
            "worker.complete",
        ]
        .map(str::to_owned)
        .into()
    }
    fn docs(&self, _: CodemodeRole) -> Vec<ToolDoc> {
        vec![
            documented(
                "skill.read",
                Some("skill"),
                tool_prompts::worker::SKILL_READ,
                object("name:s path?:s"),
                json!({}),
            ),
            documented(
                "skill.list",
                Some("skill"),
                tool_prompts::worker::SKILL_LIST,
                object("offset?:n"),
                json!({}),
            ),
            documented(
                "worker.update_todos",
                Some("worker"),
                tool_prompts::worker::WORKER_UPDATE_TODOS,
                json!({"type":"object","properties":{"todos":{"type":"array","items":{"oneOf":[object("text:s done:b"),object("id:s text:s required:b status:s reason?:s")]},"maxItems":32}},"required":["todos"],"additionalProperties":false}),
                json!({}),
            ),
            documented(
                "worker.message_leader",
                Some("worker"),
                tool_prompts::worker::WORKER_MESSAGE_LEADER,
                object("kind:s text:s"),
                json!({}),
            ),
            catalog::manage_script_doc(),
            documented(
                "worker.complete",
                Some("worker"),
                tool_prompts::worker::WORKER_COMPLETE,
                json!({
                    "type":"object","additionalProperties":false,"required":["report"],
                    "properties":{
                        "report":{"type":"string"},
                        "checks":{"type":"array","items":object("check:s passed:b evidence:s"),"maxItems":16}
                    }
                }),
                json!({}),
            ),
        ]
    }
    fn dispatch<'a>(
        &'a self,
        role: CodemodeRole,
        name: &'a str,
        args: Value,
        cancel: watch::Receiver<bool>,
    ) -> Reply<'a, Result<Value, String>> {
        Box::pin(async move {
            if role != CodemodeRole::BuildWorker
                || !self.valid().await
                || *cancel.borrow()
                || self.completed.get().is_some()
            {
                return Err("Worker grant closed".into());
            }
            if name == "skill.read" {
                return toolkits::codemode_skill(self.run.data_root.clone(), args).await;
            }
            if name == "skill.list" {
                return toolkits::codemode_skill_list(self.run.data_root.clone(), args).await;
            }
            if name == "script.manage" {
                return toolkits::scripts::invoke_codemode(
                    self.run.data_root.clone(),
                    &self.run.build.mission_id,
                    &args,
                )
                .await;
            }
            let _lock = self.write_lock.lock().await;
            if self.completed.get().is_some() || *cancel.borrow() || !self.valid().await {
                return Err("Worker grant closed".into());
            }
            let file = self.run.data_root.join("host.sqlite3");
            if name == "worker.complete" {
                if !exact(&args, &["report"]) && !exact(&args, &["report", "checks"]) {
                    return Err("Expected report".into());
                }
                let Ok(report) = field(&args, "report", 32768) else {
                    return Ok(
                        json!({"code":"precondition_failed","reason":"A nonempty report of at most 32 KiB is required"}),
                    );
                };
                {
                    let run = &self.run;
                    let mut conn = db::connect_sqlite(&file, db::Policy::Worker)
                        .await
                        .map_err(|_| "Cannot read checklist")?;
                    let items = crate::worker_execution::todos::read(
                        &mut conn,
                        &run.build.build_id,
                        &run.attempt.slice_id,
                    )
                    .await
                    .map_err(|_| "Cannot read checklist")?;
                    if items
                        .as_deref()
                        .is_some_and(|items| !crate::worker_execution::todos::can_complete(items))
                    {
                        return Ok(
                            json!({"code":"precondition_failed","reason":"Resolve required todo items before completing"}),
                        );
                    }
                    if let Some(handoff) = crate::worker_execution::todos::launch_handoff(
                        &mut conn,
                        &run.build.build_id,
                        &run.attempt.slice_id,
                    )
                    .await
                    .map_err(|_| "Cannot read acceptance checks")?
                        && !crate::worker_execution::todos::checks_passed(
                            &handoff.acceptance_checks,
                            &args["checks"],
                        )
                    {
                        return Ok(
                            json!({"code":"precondition_failed","reason":"Report passing evidence for each assigned acceptance check"}),
                        );
                    }
                }
                let sealed = if self.run.mission_workspace() {
                    checkpoint::seal_mission_worktree(
                        &self.run,
                        &self.run.attempt.project_id,
                        &self.run.cwd,
                        &self.stamp,
                        &cancel,
                    )
                    .await
                    .map(|_| ())
                } else {
                    checkpoint::seal(&self.run, &self.stamp, &cancel).await
                };
                if let Err(reason) = sealed {
                    return Ok(json!({"code":"precondition_failed","reason":reason}));
                }
                let run = &self.run;
                let mut results = serde_json::Map::new();
                for companion in &self.companion_mounts {
                    let mount = &companion.mount;
                    match checkpoint::seal_mission_worktree(
                        run,
                        &mount.project_id,
                        &mount.worktree_root,
                        &companion.stamp,
                        &cancel,
                    )
                    .await
                    {
                        Ok(commit) => {
                            results.insert(mount.project_id.clone(), json!(commit));
                        }
                        Err(reason) => {
                            return Ok(
                                json!({"code":"precondition_failed","project_id":mount.project_id,"reason":reason}),
                            );
                        }
                    }
                }
                if *cancel.borrow() || !self.valid().await {
                    return Err("Worker grant closed".into());
                }
                let mut receipt = args.clone();
                if !results.is_empty() {
                    receipt["sequential_project_commits"] = Value::Object(results);
                }
                let encoded = receipt.to_string();
                db::write_sqlite_with(&file, db::Policy::Worker, async |tx| {
                    if !live_sqlx(&mut *tx, run).await.unwrap_or(false) {
                        return Err(TxError("Worker grant closed".into()));
                    }
                    sqlx::query(
                        "INSERT INTO toolkit_worker_reports(operation_id,attempt_id,report) VALUES(?,?,?)",
                    )
                    .bind(&run.operation_id)
                    .bind(&run.attempt.attempt_id)
                    .bind(encoded)
                    .execute(&mut *tx)
                    .await
                    .map_err(|_| TxError("Report already submitted".into()))?;
                    Ok(())
                })
                .await
                .map_err(|e| e.0)?;
                self.completed
                    .set(report.into())
                    .map_err(|_| "Report already submitted")?;
                return Ok(json!({"recorded":true,"verificationRequired":true}));
            }
            let run = &self.run;
            db::write_sqlite_with(&file, db::Policy::Worker, async |tx| {
                if !live_sqlx(&mut *tx, run).await.unwrap_or(false) {
                    return Err(TxError("Worker grant closed".into()));
                }
                if name == "worker.update_todos"
                    && let Some(current) =
                        crate::worker_execution::todos::read(tx, &run.build.build_id, &run.attempt.slice_id)
                            .await
                            .map_err(|_| TxError("Cannot read checklist".into()))?
                {
                    if !exact(&args, &["todos"]) {
                        return Err(TxError("Expected todos".into()));
                    }
                    let items: Vec<crate::worker_execution::todos::Item> = serde_json::from_value(args["todos"].clone())
                        .map_err(|_| TxError("Invalid orchestration checklist".into()))?;
                    crate::worker_execution::todos::validate_update(&current, &items)
                        .map_err(|reason| TxError(reason.into()))?;
                    crate::worker_execution::todos::save(tx, &run.build.build_id, &run.attempt.slice_id, &items)
                        .await
                        .map_err(|_| TxError("Cannot save checklist".into()))?;
                    return Ok(json!({"updated":true,"todos":items}));
                }
                let result = match name {
                    "worker.update_todos"
                        if exact(&args, &["todos"])
                            && args["todos"].as_array().is_some_and(|xs| {
                                xs.len() <= 32
                                    && xs.iter().all(|x| {
                                        exact(x, &["text", "done"])
                                            && field(x, "text", 256).is_ok()
                                            && x["done"].is_boolean()
                                    })
                            }) =>
                    {
                        sqlx::query(
                            "INSERT INTO toolkit_worker_todos VALUES(?,?,?) ON CONFLICT(attempt_id) DO UPDATE SET operation_id=excluded.operation_id,items=excluded.items",
                        )
                        .bind(&run.attempt.attempt_id)
                        .bind(&run.operation_id)
                        .bind(args["todos"].to_string())
                        .execute(&mut *tx)
                        .await
                        .map_err(|_| TxError("Cannot save checklist".into()))?;
                        json!({"updated":true})
                    }
                    "worker.message_leader"
                        if exact(&args, &["kind", "text"])
                            && field(&args, "text", 4096).is_ok()
                            && matches!(
                                args["kind"].as_str(),
                                Some("progress" | "question" | "blocker")
                            ) =>
                    {
                        let id = uuid::Uuid::new_v4().to_string();
                        sqlx::query(
                            "INSERT INTO toolkit_leader_turns(turn_id,mission_id,build_id,round,source_operation,attempt_id,message,state)
                             SELECT ?1,?2,build_id,round,?3,?4,?5,'queued' FROM lifecycle_state WHERE build_id=?6",
                        )
                        .bind(&id)
                        .bind(&run.build.mission_id)
                        .bind(&run.operation_id)
                        .bind(&run.attempt.attempt_id)
                        .bind(args.to_string())
                        .bind(&run.build.build_id)
                        .execute(&mut *tx)
                        .await
                        .map_err(|_| TxError("Cannot queue Leader note".into()))?;
                        json!({"queued":true,"delivered":false,"turn_id":id})
                    }
                    _ => return Err(TxError("Invalid Worker tool arguments".into())),
                };
                Ok(result)
            })
            .await
            .map_err(|e| e.0)
        })
    }
}

type ProviderFactory = Arc<
    dyn Fn(&Harnesses, &RunRequest, CodemodePortConfig) -> sakti_runtime_contract::RunPort
        + Send
        + Sync,
>;
pub(crate) fn worker_port(harnesses: Harnesses, slots: Arc<SlotController>) -> WorkerPort {
    production_port(harnesses, slots, None)
}

pub(crate) fn native_worker_port(
    harnesses: Harnesses,
    slots: Arc<SlotController>,
    store: PathBuf,
) -> WorkerPort {
    production_port(harnesses, slots, Some(store))
}

fn production_port(
    harnesses: Harnesses,
    slots: Arc<SlotController>,
    store: Option<PathBuf>,
) -> WorkerPort {
    assembled(
        harnesses,
        slots,
        Arc::new(|h, r, c| port::codemode_port(h, &r.attempt_id, r.selection.clone(), c)),
        None,
        store,
    )
}
fn assembled(
    harnesses: Harnesses,
    slots: Arc<SlotController>,
    factory: ProviderFactory,
    helper: Option<PathBuf>,
    store: Option<PathBuf>,
) -> WorkerPort {
    Arc::new(move |run, events, stop| {
        let (host, slots) = (harnesses.clone(), slots.clone());
        let (factory, helper) = (factory.clone(), helper.clone());
        let store = store.clone();
        Box::pin(async move {
            let pre = |code| RunFailure {
                code,
                dispatch: DispatchState::NotDispatched,
            };
            let post = |code| RunFailure {
                code,
                dispatch: DispatchState::Dispatched,
            };
            harnesses::roles::codemode_ready(&run.selection.configuration.agent_id).map_err(pre)?;
            if run.data_root != host.root()
                || run.checkpoint.is_some()
                || run.answer.is_some()
                || crate::work_slices::store::uuid(&run.operation_id).as_ref()
                    != Some(&run.operation_id)
                || !run.workspace_address_matches()
            {
                return Err(pre(E::PolicyUnsupported));
            }
            let slot = slots
                .operation(&run.operation_id)
                .ok_or_else(|| pre(E::PolicyUnsupported))?;
            let (stamp, common, project_name, roots, companion_mounts) = {
                let cwd_check = run.cwd.clone();
                tokio::task::spawn_blocking(move || git::exact(&cwd_check).map(|_| ()))
                    .await
                    .map_err(|_| pre(E::Unavailable))?
                    .map_err(|_| pre(E::PolicyUnsupported))?;
                let mut db =
                    db::connect_sqlite(&run.data_root.join("host.sqlite3"), db::Policy::Worker)
                        .await
                        .map_err(|_| pre(E::Unavailable))?;
                if run.mission_workspace()
                    && !run
                        .is_sequential_builder(&mut db)
                        .await
                        .map_err(|_| pre(E::Unavailable))?
                {
                    return Err(pre(E::PolicyUnsupported));
                }
                let stamp: String = sqlx::query_scalar(
                    "SELECT directory_id FROM lifecycle_worker_attempts WHERE attempt_id=?1 AND build_id=?2 AND path=?3",
                )
                .bind(&run.attempt.attempt_id)
                .bind(&run.build.build_id)
                .bind(run.cwd.to_str())
                .fetch_one(&mut db)
                .await
                .map_err(|_| pre(E::PolicyUnsupported))?;
                let (common, project_name): (String, String) =
                    sqlx::query_as("SELECT common_dir,name FROM projects WHERE project_id=?")
                        .bind(&run.attempt.project_id)
                        .fetch_one(&mut db)
                        .await
                        .map_err(|_| pre(E::PolicyUnsupported))?;
                let roots: Vec<PathBuf> = sqlx::query_scalar::<_, String>(
                    "SELECT root_path FROM projects UNION SELECT common_dir FROM projects",
                )
                .fetch_all(&mut db)
                .await
                .map_err(|_| pre(E::Unavailable))?
                .into_iter()
                .map(PathBuf::from)
                .collect();
                let companion_mounts = builder_mounts(&mut db, &run).await.map_err(pre)?;
                (stamp, common, project_name, roots, companion_mounts)
            };
            let r = run.clone();
            let native_store = store.clone();
            let (cwd, _scratch, stamp, binding, roots, supervisor) =
                tokio::task::spawn_blocking(move || {
                    if git::stamp(&r.cwd).ok().as_ref() != Some(&stamp) {
                        return Err(E::PolicyUnsupported);
                    }
                    let expected = Binding::worker_branch(&r);
                    let binding = Binding::capture(&r.cwd, &expected, common.into())
                        .ok_or(E::PolicyUnsupported)?;
                    let supervisor = match helper {
                        None => Supervisor::new(&r.data_root),
                        Some(bin) => Supervisor::with_helper_bin(&r.data_root, &bin),
                    }
                    .map_err(|_| E::Unavailable)?;
                    let (cwd, scratch) = if let Some(store) = &native_store {
                        let cwd = store.join("cwd");
                        match fs::DirBuilder::new().mode(0o700).create(&cwd) {
                            Ok(()) => {}
                            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                            Err(_) => return Err(E::PolicyUnsupported),
                        }
                        harnesses::roles::private_empty(&cwd)?;
                        (cwd, None)
                    } else {
                        let path = r.data_root.join(format!("worker-{}", r.operation_id));
                        fs::DirBuilder::new()
                            .mode(0o700)
                            .create(&path)
                            .map_err(|_| E::PolicyUnsupported)?;
                        let scratch = PrivateDir(
                            path.clone(),
                            git::stamp(&path).map_err(|_| E::PolicyUnsupported)?,
                        );
                        (path, Some(scratch))
                    };
                    Ok((cwd, scratch, stamp, binding, roots, supervisor))
                })
                .await
                .map_err(|_| pre(E::Unavailable))?
                .map_err(pre)?;
            let mut prompt = run
                .task_prompt_sqlx(
                    sakti_runtime_contract::prompts::worker_task(&json!({
                        "operation": run.operation_id,
                        "build": run.build,
                        "attempt": run.attempt,
                        "slice": run.slice,
                        "specification": run.specification
                    })),
                    store.is_some(),
                )
                .await
                .map_err(pre)?;
            if !companion_mounts.is_empty() {
                prompt.push_str(
                    "\nWork through the approved Sequential checklist in this session. Multiple Project worktrees are assigned. Use the offered cwd alias with bash, and the Project selector with a relative path for file tools. worker.complete records all assigned Project results together for Verify.",
                );
            }
            let ch = Arc::new(Events {
                id: run.attempt.attempt_id.clone(),
                op: run.operation_id.clone(),
                events: events.clone(),
            });
            let broker = ApprovalBroker::open(run.data_root.clone());
            let switch = broker.clone();
            let sr = run.clone();
            let approved = Arc::new(ApprovalContext {
                broker: broker.clone(),
                mission_id: run.build.mission_id.clone(),
                initial_mode: run.permission_mode,
                can_switch_mode: true,
                mode_switcher: Some(Arc::new(move |mode| {
                    let b = switch.clone();
                    let r = sr.clone();
                    Box::pin(async move {
                        let mission_id = r.build.mission_id.clone();
                        let build_id = r.build.build_id.clone();
                        b.commit_switch_sqlx(&mission_id, &build_id, mode, async move |tx| {
                            live_sqlx(tx, &r).await
                        })
                        .await
                    })
                })),
                slot_releaser: Some(Arc::new(Pause {
                    slot: slot.clone(),
                    stop: stop.clone(),
                })),
            });
            let mut projects = vec![ProjectMount {
                project_id: run.attempt.project_id.clone(),
                name: if companion_mounts.is_empty() {
                    run.slice.title.clone()
                } else {
                    project_name
                },
                worktree_root: run.cwd.clone(),
                pinned_commit: None,
            }];
            projects.extend(
                companion_mounts
                    .iter()
                    .map(|companion| companion.mount.clone()),
            );
            let domain = Arc::new(WorkerDispatcher {
                run: run.clone(),
                stamp,
                binding,
                companion_mounts,
                approved,
                completed: OnceLock::new(),
                write_lock: Arc::default(),
            });
            let policy = Arc::new(PathPolicy {
                role: CodemodeRole::BuildWorker,
                host_data_dir: run.data_root.clone(),
                home_dir: std::env::var_os("HOME").map(PathBuf::from),
                projects,
                other_registered_project_roots: roots,
                allowed_external_roots: None,
            });
            let config = CodemodePortConfig {
                scope: Scope::Worker,
                conversation_id: ch.id.clone(),
                turn_id: ch.op.clone(),
                policy,
                registry: Arc::new(CodemodeRegistry::default()),
                domain: Some(domain.clone()),
                index: None,
                events: ch.clone(),
                supervisor,
            };
            let req = RunRequest {
                attempt_id: ch.op.clone(),
                selection: run.selection.clone(),
                data_dir: run.data_root.clone(),
                cwd,
                purpose: RunPurpose::Worker,
                history: vec![],
                prompt,
                instructions: tool_prompts::worker::CODEMODE_POLICY.into(),
            };
            let worker_view = if store.is_some() {
                let current = config
                    .model_turn_view()
                    .ok_or_else(|| pre(E::PolicyUnsupported))?;
                Some(
                    toolkits::WorkerModelView::load_sqlx(&run, current)
                        .await
                        .ok_or_else(|| pre(E::Unavailable))?,
                )
            } else {
                None
            };
            let (signals, mut sr) = mpsc::channel(8);
            let provider = toolkits::WORKER_BINDING.sync_scope(
                toolkits::WorkerChannel {
                    events: signals,
                    pause: slot.clock(),
                    view: worker_view.clone(),
                    native: store.map(|path| Arc::new((run.clone(), path))),
                },
                || factory(&host, &req, config),
            );
            let (tx, mut rx) = mpsc::channel(16);
            let relay = async {
                let (mut open, mut texts) = (true, true);
                while open || texts {
                    let evt = tokio::select! {biased;
                        s=sr.recv(),if open=>match s{Some(WorkerSignal::Launched(p,a))=>WorkerEvent::Launched(p,a),
                            Some(WorkerSignal::Native(event))=>WorkerEvent::Native(event),
                            Some(WorkerSignal::Dispatch(a))=>WorkerEvent::Dispatch(a),Some(WorkerSignal::ReapFailed)=>WorkerEvent::ReapFailed,
                            Some(WorkerSignal::Text(_))=>continue,None=>{open=false;continue}},
                        s=rx.recv(),if texts=>match s{Some(RunEvent::TextDelta(delta))=>WorkerEvent::Text(delta),None=>{texts=false;continue}},
                    };
                    if events.send(evt).await.is_err() {
                        break;
                    }
                }
            };
            let invoke = async move { provider(req, tx, stop).await };
            let (result, ()) = tokio::join!(invoke, relay);
            // A completed turn may be followed by another turn in the same native session.
            broker
                .interrupt_conversation(Scope::Worker, &run.attempt.attempt_id, result.is_err())
                .await;
            result?;
            if let Some(report) = domain.completed.get() {
                let (tx, rx) = oneshot::channel();
                events
                    .send(WorkerEvent::CompletionReport(report.clone(), tx))
                    .await
                    .map_err(|_| post(E::Cancelled))?;
                rx.await.map_err(|_| post(E::Protocol))?;
            } else if run.follow_up.is_none() && !run.interacting_with_user().await.map_err(post)? {
                return Err(post(E::Protocol));
            }
            if let Some(view) = worker_view {
                let r = run.clone();
                let _ = tokio::task::spawn_blocking(move || view.accepted(&r)).await;
            }
            Ok(())
        })
    })
}

#[cfg(test)]
#[allow(dead_code, reason = "Used by worker_codemode integration test")]
pub(crate) fn fixture_port(
    h: Harnesses,
    slots: Arc<SlotController>,
    ws: crate::ws::WsHub,
    helper: PathBuf,
    f: ProviderFactory,
) -> WorkerPort {
    h.set_ws_publisher(Arc::new(move |scope, id, turn_id, event| {
        ws.publish(scope, id, turn_id, event);
    }));
    assembled(h, slots, f, Some(helper), None)
}
