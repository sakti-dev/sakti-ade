//! The durable row is the receipt, not authority to resume. Only its original
//! live owner may accept one decision. Nothing here reconstructs a waiter.
use super::super::workspace::bash;
use super::supervisor::SupervisorEvents;
use crate::{
    db::{
        self,
        activity::{self, Scope},
        codemode::{self, approvals as ledger},
    },
    lifecycle_contract::PermissionMode,
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State, rejection::PathRejection},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_protocol::{
    ApprovalDecision as Decision, ApprovalDecisionRequest as DecisionRequest,
    ApprovalDecisionResponse, ApprovalStatus as Status, PendingApprovalCard as Card,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::{
        Arc, LazyLock, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::{oneshot, watch};
use uuid::Uuid;

pub(crate) trait SlotReleaser: Send + Sync {
    fn release_for_approval(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
    fn reacquire_after_approval(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>>;
}
pub(crate) type ModeSwitcher = Arc<
    dyn Fn(PermissionMode) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;
#[derive(Clone)]
pub(crate) struct ApprovalContext {
    pub(crate) broker: Arc<ApprovalBroker>,
    pub(crate) mission_id: String,
    pub(crate) initial_mode: PermissionMode,
    pub(crate) can_switch_mode: bool,
    pub(crate) mode_switcher: Option<ModeSwitcher>,
    pub(crate) slot_releaser: Option<Arc<dyn SlotReleaser>>,
}
pub(super) fn target_label(name: &str, args: &Value) -> Option<String> {
    match name {
        "bash" => None, // The supervisor writes only the resolved virtual cwd.
        "hashline_edit" => args
            .get("input")
            .and_then(Value::as_str)
            .and_then(|input| sakti_hashline_edit::peek_single_section_path(input).ok()),
        "apply_patch" => {
            let input = args.get("input").and_then(Value::as_str)?;
            let parsed = sakti_apply_patch::parse_patch(input).ok()?;
            let mut paths = Vec::new();
            for hunk in &parsed.hunks {
                let p = match hunk {
                    sakti_apply_patch::Hunk::AddFile { path, .. }
                    | sakti_apply_patch::Hunk::DeleteFile { path } => path.to_string_lossy(),
                    sakti_apply_patch::Hunk::UpdateFile {
                        path, move_path, ..
                    } => move_path.as_ref().unwrap_or(path).to_string_lossy(),
                };
                if !paths.iter().any(|existing: &String| existing == p.as_ref()) {
                    paths.push(p.into_owned());
                }
            }
            match paths.as_slice() {
                [] => None,
                [one] => Some(one.clone()),
                [first, rest @ ..] => Some(format!("{first} (+{} more)", rest.len())),
            }
        }
        "web_fetch" => args.get("url").and_then(Value::as_str).map(str::to_owned),
        "skill.read" => {
            let skill = args.get("name").and_then(Value::as_str)?;
            match args
                .get("path")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty() && *p != "SKILL.md")
            {
                Some(path) => Some(format!("{skill}/{path}")),
                None => Some(skill.to_owned()),
            }
        }
        _ => args.get("path").and_then(Value::as_str).map(str::to_owned),
    }
}

#[cfg(test)]
#[test]
fn edit_and_web_activity_targets_follow_tool_arguments() {
    assert_eq!(
        target_label(
            "hashline_edit",
            &serde_json::json!({"input":"[src/lib.rs#1234]\nPUT 1.=1:\n+new"})
        )
        .as_deref(),
        Some("src/lib.rs")
    );
    assert_eq!(
        target_label("apply_patch", &serde_json::json!({
            "input":"*** Begin Patch\n*** Add File: a.txt\n+a\n*** Add File: b.txt\n+b\n*** End Patch"
        }))
        .as_deref(),
        Some("a.txt (+1 more)")
    );
    assert_eq!(
        target_label(
            "web_fetch",
            &serde_json::json!({"url":"https://example.org/docs"})
        )
        .as_deref(),
        Some("https://example.org/docs")
    );
}

pub(super) fn mutation(tool: &str) -> bool {
    matches!(
        tool,
        "edit" | "hashline_edit" | "apply_patch" | "write" | "bash" | "script.manage"
    )
}
pub(crate) fn needs_approval(mode: PermissionMode, tool: &str) -> bool {
    match mode {
        PermissionMode::AskForApproval => mutation(tool),
        PermissionMode::AcceptEdits => matches!(tool, "bash" | "script.manage"),
        PermissionMode::FullAccess => false,
    }
}
pub(crate) fn mode_key(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::AskForApproval => "ask_for_approval",
        PermissionMode::AcceptEdits => "accept_edits",
        PermissionMode::FullAccess => "full_access",
    }
}
pub(crate) fn parse_mode(mode: &str) -> Option<PermissionMode> {
    match mode {
        "ask_for_approval" => Some(PermissionMode::AskForApproval),
        "accept_edits" => Some(PermissionMode::AcceptEdits),
        "full_access" => Some(PermissionMode::FullAccess),
        _ => None,
    }
}
fn narrower(old: PermissionMode, new: PermissionMode) -> bool {
    use PermissionMode::*;
    matches!(
        (old, new),
        (FullAccess, AskForApproval | AcceptEdits) | (AcceptEdits, AskForApproval)
    )
}
static HOSTS: LazyLock<Mutex<BTreeMap<PathBuf, Weak<ApprovalBroker>>>> =
    LazyLock::new(Mutex::default);
pub(crate) struct ApprovalBroker {
    root: PathBuf,
    state: tokio::sync::Mutex<LiveState>,
}
#[derive(Default)]
struct LiveState {
    runs: BTreeMap<String, Weak<Lease>>,
    pending: BTreeMap<String, Arc<Pending>>,
    queues: BTreeMap<(&'static str, String), Weak<Queue>>,
    session_grants: VecDeque<SessionGrant>,
}
struct SessionGrant {
    scope: &'static str,
    conversation: String,
    mission: String,
    native_session: String,
    mode: PermissionMode,
    target: bash::ApprovalTarget,
}
#[derive(Default)]
struct Queue {
    tail: Mutex<Option<oneshot::Receiver<()>>>,
    active: Arc<tokio::sync::RwLock<()>>,
    script: Arc<tokio::sync::Mutex<()>>,
}
pub(super) struct Ticket {
    prev: Option<oneshot::Receiver<()>>,
    _next: oneshot::Sender<()>,
}
impl Ticket {
    pub(super) async fn ready(&mut self) {
        if let Some(rx) = self.prev.take() {
            let _ = rx.await;
        }
    }
}
pub(super) struct Lease {
    pub(super) ctx: Arc<ApprovalContext>,
    scope: Scope,
    cid: String,
    turn: String,
    script: String,
    mode: Mutex<PermissionMode>,
    pub(super) stop: watch::Sender<bool>,
    queue: Arc<Queue>,
    session: Option<String>,
    events: Arc<dyn SupervisorEvents>,
}
pub(super) enum DecisionResult {
    Allow,
    Deny(Option<String>),
    Recheck,
    Stopped,
}
struct Pending {
    lease: Arc<Lease>,
    ordinal: u32,
    id: String,
    issued_mode: PermissionMode,
    composer_mode: Mutex<Option<PermissionMode>>,
    session_target: Option<bash::ApprovalTarget>,
    answer: Mutex<Option<oneshot::Sender<DecisionResult>>>,
    claimed: AtomicBool,
    abandoned: AtomicBool,
    stop: watch::Receiver<bool>,
}
tokio::task_local! { static SWITCH: Arc<Pending>; }
pub(super) struct Wait {
    p: Arc<Pending>,
    pub(super) rx: oneshot::Receiver<DecisionResult>,
    retired: bool,
}
impl Wait {
    pub(super) async fn retire(&mut self) {
        self.p.abandoned.store(true, Ordering::Release);
        self.p.lease.ctx.broker.retire(&self.p.id, false).await;
        self.retired = true;
    }
}
impl Drop for Wait {
    fn drop(&mut self) {
        if self.retired {
            return;
        }
        self.p.abandoned.store(true, Ordering::Release);
        let pending = self.p.clone();
        tokio::spawn(async move {
            pending.lease.ctx.broker.retire(&pending.id, false).await;
        });
    }
}
fn db_err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
const PERSISTED_MODE: &str =
    "SELECT w.mode FROM mission_delivery_gate g LEFT JOIN worker_modes w USING(build_id)
     WHERE g.mission_id=? AND g.build_id IS NOT NULL";

async fn persisted(
    db: &mut SqliteConnection,
    mid: &str,
    default: PermissionMode,
) -> sqlx::Result<PermissionMode> {
    match sqlx::query_scalar::<_, Option<String>>(PERSISTED_MODE)
        .bind(mid)
        .fetch_optional(&mut *db)
        .await?
    {
        Some(Some(mode)) => {
            parse_mode(&mode).ok_or_else(|| sqlx::Error::Protocol("Invalid permission mode".into()))
        }
        Some(None) => match crate::db::mission_permissions::effective_mode_sqlx(db, mid).await? {
            Some(mode) => parse_mode(&mode)
                .ok_or_else(|| sqlx::Error::Protocol("Invalid permission mode".into())),
            None => Ok(default),
        },
        None => Err(sqlx::Error::RowNotFound),
    }
}
impl ApprovalContext {
    async fn persisted_mode(
        &self,
        db: &mut SqliteConnection,
        scope: Scope,
    ) -> sqlx::Result<PermissionMode> {
        let mode: Option<String> = match scope {
            Scope::Onboarding => {
                sqlx::query_scalar(
                    "SELECT json_extract(o.document, '$.permission_mode') FROM project_onboarding o
                 JOIN onboarding_missions m USING(project_id) WHERE m.mission_id=?",
                )
                .bind(&self.mission_id)
                .fetch_one(db)
                .await?
            }
            _ if self.can_switch_mode || self.mode_switcher.is_some() => {
                return persisted(db, &self.mission_id, self.initial_mode).await;
            }
            Scope::Specify => {
                crate::db::mission_permissions::effective_mode_sqlx(db, &self.mission_id).await?
            }
            _ => None,
        };
        mode.map_or(Ok(self.initial_mode), |mode| {
            parse_mode(&mode).ok_or_else(|| sqlx::Error::Protocol("Invalid permission mode".into()))
        })
    }
}
impl ApprovalBroker {
    pub(crate) fn open(root: PathBuf) -> Arc<Self> {
        let root = root.canonicalize().unwrap_or(root);
        let mut map = HOSTS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(b) = map.get(&root).and_then(Weak::upgrade) {
            return b;
        }
        map.retain(|_, w| w.strong_count() > 0);
        let b = Arc::new(Self {
            root: root.clone(),
            state: tokio::sync::Mutex::default(),
        });
        map.insert(root, Arc::downgrade(&b));
        b
    }
    async fn connect(&self) -> sqlx::Result<SqliteConnection> {
        db::connect_sqlite(&self.root.join("host.sqlite3"), db::Policy::Worker).await
    }

    pub(super) async fn register(
        ctx: Arc<ApprovalContext>,
        scope: Scope,
        cid: &str,
        turn: &str,
        script: &str,
        events: Arc<dyn SupervisorEvents>,
        session: Option<&str>,
    ) -> Result<Arc<Lease>, String> {
        let broker = ctx.broker.clone();
        let mut state = broker.state.lock().await;
        state.runs.retain(|_, v| v.strong_count() > 0);
        state.queues.retain(|_, v| v.strong_count() > 0);
        let key = (scope.key(), turn.to_owned());
        let queue = state
            .queues
            .get(&key)
            .and_then(Weak::upgrade)
            .unwrap_or_default();
        state.queues.insert(key, Arc::downgrade(&queue));
        // Reconcile a mode PUT that committed after dispatch but before this
        // script registered. A missing row retains the adapter's initial default.
        let mut conn = broker.connect().await.map_err(db_err)?;
        let mode = ctx.persisted_mode(&mut conn, scope).await.map_err(db_err)?;
        let run = Arc::new(Lease {
            scope,
            cid: cid.into(),
            turn: turn.into(),
            script: script.into(),
            ctx,
            mode: Mutex::new(mode),
            stop: watch::channel(false).0,
            queue,
            session: session.map(str::to_owned),
            events,
        });
        state.runs.insert(script.to_owned(), Arc::downgrade(&run));
        Ok(run)
    }
    pub(crate) async fn on_permission_mode_changed(
        &self,
        mid: &str,
        old: PermissionMode,
        new: PermissionMode,
    ) {
        let (narrow, ids) = {
            let mut state = self.state.lock().await;
            if old != new {
                state.session_grants.retain(|grant| grant.mission != mid);
            }
            // Several PUTs may commit before their notifications run. Never let an
            // older broadening notification overwrite a later, stricter database value.
            let observed = match self.connect().await {
                Ok(mut conn) => persisted(&mut conn, mid, new).await.ok(),
                Err(_) => None,
            };
            let mode = observed.unwrap_or(PermissionMode::AskForApproval);
            let narrow = narrower(old, new) || observed.is_none() || narrower(new, mode);
            for r in state.runs.values().filter_map(Weak::upgrade).filter(|r| {
                r.ctx.mission_id == mid && (r.ctx.can_switch_mode || r.ctx.mode_switcher.is_some())
            }) {
                *r.mode.lock().unwrap_or_else(|e| e.into_inner()) = mode;
                if narrow {
                    r.stop.send_replace(true);
                }
            }
            let ids = state
                .pending
                .values()
                .filter(|p| p.lease.ctx.mission_id == mid && (narrow || p.issued_mode != mode))
                .map(|w| w.id.clone())
                .collect::<Vec<_>>();
            (narrow, ids)
        };
        for id in ids {
            self.retire(&id, !narrow).await;
        }
    }

    /// A composer pick changes policy for future calls. An offered approval
    /// stays bound to its exact command and still needs a human decision.
    pub(crate) async fn change_composer_mode<E>(
        &self,
        mission: &str,
        mode: PermissionMode,
        update: impl Future<Output = Result<(), E>>,
    ) -> Result<(), E> {
        let mut state = self.state.lock().await;
        update.await?;
        state
            .session_grants
            .retain(|grant| grant.mission != mission);
        for pending in state
            .pending
            .values()
            .filter(|p| p.lease.ctx.mission_id == mission)
        {
            *pending
                .composer_mode
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(mode);
        }
        for lease in state.runs.values().filter_map(Weak::upgrade) {
            if lease.ctx.mission_id != mission {
                continue;
            }
            let paused = state
                .pending
                .values()
                .any(|p| Arc::ptr_eq(&p.lease, &lease));
            let mut previous = lease.mode.lock().unwrap_or_else(|e| e.into_inner());
            if !paused && narrower(*previous, mode) {
                lease.stop.send_replace(true);
            }
            *previous = mode;
        }
        Ok(())
    }
    pub(crate) async fn interrupt_conversation(
        &self,
        scope: Scope,
        cid: &str,
        clear_session_grants: bool,
    ) {
        let ids = {
            let mut state = self.state.lock().await;
            if clear_session_grants {
                state
                    .session_grants
                    .retain(|grant| grant.scope != scope.key() || grant.conversation != cid);
            }
            for r in state.runs.values().filter_map(Weak::upgrade) {
                if r.scope.key() == scope.key() && r.cid == cid {
                    r.stop.send_replace(true);
                }
            }
            state
                .pending
                .values()
                .filter(|p| p.lease.scope.key() == scope.key() && p.lease.cid == cid)
                .map(|p| p.id.clone())
                .collect::<Vec<_>>()
        };
        for id in ids {
            self.retire(&id, false).await;
        }
    }
    async fn retire(&self, id: &str, recheck: bool) {
        let p = {
            let mut state = self.state.lock().await;
            let Some(p) = state.pending.get(id).cloned() else {
                return;
            };
            let updated = db::write_sqlite(
                &self.root.join("host.sqlite3"),
                db::Policy::Worker,
                async |tx| {
                    ledger::interrupt(tx, id, activity::now()).await?;
                    p.clear_sqlx(tx).await
                },
            )
            .await;
            if updated.is_err() {
                tracing::warn!(event = "codemode_approval_interrupt_persistence_failed");
            }
            state.pending.remove(id);
            p
        };
        p.complete(
            Status::Interrupted,
            if recheck {
                DecisionResult::Recheck
            } else {
                DecisionResult::Stopped
            },
        )
        .await;
    }
    // Called only by the approval endpoint's exact task-local decision. Both
    // the durable mode and consumed approval are committed or neither is.
    pub(crate) async fn commit_switch_sqlx(
        &self,
        mid: &str,
        build: &str,
        new: PermissionMode,
        valid: impl AsyncFnOnce(&mut SqliteConnection) -> sqlx::Result<bool>,
    ) -> Result<(), String> {
        struct SwitchError(String);
        impl From<sqlx::Error> for SwitchError {
            fn from(error: sqlx::Error) -> Self {
                Self(db_err(error))
            }
        }
        let p = SWITCH
            .try_with(Arc::clone)
            .map_err(|_| "no live switch request")?;
        let (old, status) = {
            let mut state = self.state.lock().await;
            if p.lease.ctx.mission_id != mid
                || !state.pending.get(&p.id).is_some_and(|q| Arc::ptr_eq(q, &p))
                || p.stopped()
            {
                return Err("stale approval".into());
            }
            let (old, status) = db::write_sqlite_with(
                &self.root.join("host.sqlite3"),
                db::Policy::Worker,
                async |tx| -> Result<(PermissionMode, Status), SwitchError> {
                    let exact: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM mission_delivery_gate WHERE mission_id=? AND build_id=?)",
                    )
                    .bind(mid)
                    .bind(build)
                    .fetch_one(&mut *tx)
                    .await?;
                    if !exact || !valid(&mut *tx).await? {
                        return Err(SwitchError("stale mission mode".into()));
                    }
                    let raw: Option<String> = sqlx::query_scalar(
                        "SELECT mode FROM worker_modes WHERE build_id=?",
                    )
                    .bind(build)
                    .fetch_optional(&mut *tx)
                    .await?;
                    let old = match raw {
                        Some(v) => parse_mode(&v)
                            .ok_or_else(|| SwitchError("invalid mode".into()))?,
                        None => p.issued_mode,
                    };
                    if old != p.issued_mode {
                        return Err(SwitchError("mission permission mode changed".into()));
                    }
                    let req = DecisionRequest {
                        decision: Decision::SwitchMode,
                        note: None,
                        mode: Some(mode_key(new).into()),
                    };
                    let status = if narrower(old, new) {
                        let now_ms = i64::try_from(activity::now())
                            .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
                        let updated = sqlx::query(
                            "UPDATE codemode_pending_approvals SET status='interrupted',switched_mode=?,resolved_ms=max(created_ms,?) WHERE approval_id=? AND status='pending'",
                        )
                        .bind(mode_key(new))
                        .bind(now_ms)
                        .bind(&p.id)
                        .execute(&mut *tx)
                        .await?
                        .rows_affected();
                        if updated != 1 {
                            return Err(SwitchError("stale approval".into()));
                        }
                        Status::Interrupted
                    } else {
                        ledger::resolve(&mut *tx, &p.id, &req, activity::now())
                            .await?
                            .ok_or_else(|| SwitchError("stale approval".into()))?
                    };
                    sqlx::query(
                        "INSERT INTO worker_modes(build_id,mode) VALUES(?,?) ON CONFLICT(build_id) DO UPDATE SET mode=excluded.mode",
                    )
                    .bind(build)
                    .bind(mode_key(new))
                    .execute(&mut *tx)
                    .await?;
                    p.clear_sqlx(&mut *tx).await?;
                    Ok((old, status))
                },
            )
            .await
            .map_err(|e| e.0)?;
            state.pending.remove(&p.id);
            (old, status)
        };
        self.on_permission_mode_changed(mid, old, new).await;
        p.complete(
            status,
            if status == Status::Interrupted {
                DecisionResult::Stopped
            } else {
                DecisionResult::Recheck
            },
        )
        .await;
        Ok(())
    }
}
impl Lease {
    async fn notify_script(&self, db: &mut SqliteConnection) {
        if let Ok(script) = codemode::run_summary(db, &self.script).await {
            self.events.on_script_updated(script);
        }
    }

    pub(super) fn will_pause(&self, name: &str) -> bool {
        needs_approval(*self.mode.lock().unwrap_or_else(|e| e.into_inner()), name)
    }

    pub(super) async fn still_allowed(&self) -> bool {
        if *self.stop.borrow() {
            return false;
        }
        let old = *self.mode.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut db) = self.ctx.broker.connect().await else {
            return false;
        };
        self.ctx
            .persisted_mode(&mut db, self.scope)
            .await
            .is_ok_and(|now| !narrower(old, now))
            && !*self.stop.borrow()
    }
    pub(super) async fn script_turn(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.queue.script.clone().lock_owned().await
    }
    pub(super) async fn quiesce(&self, write: bool) -> Box<dyn Send> {
        if write {
            Box::new(self.queue.active.clone().write_owned().await)
        } else {
            Box::new(self.queue.active.clone().read_owned().await)
        }
    }
    pub(super) fn ticket(&self) -> Ticket {
        let (send, rx) = oneshot::channel();
        Ticket {
            prev: self
                .queue
                .tail
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .replace(rx),
            _next: send,
        }
    }
    pub(super) async fn offer(
        self: &Arc<Self>,
        name: &str,
        (args, target): (&Value, Option<&bash::ApprovalTarget>),
        line: Option<u32>,
        ordinal: u32,
        stop: watch::Receiver<bool>,
    ) -> Result<Option<Wait>, String> {
        let broker = &self.ctx.broker;
        let mut state = broker.state.lock().await;
        let mut db = broker.connect().await.map_err(db_err)?;
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(db_err)?;
        let prior = *self.mode.lock().map_err(db_err)?;
        let mode = self
            .ctx
            .persisted_mode(&mut tx, self.scope)
            .await
            .map_err(db_err)?;
        if narrower(prior, mode) {
            self.stop.send_replace(true);
            return Err("mission permission mode narrowed".into());
        }
        *self.mode.lock().map_err(db_err)? = mode;
        if *stop.borrow() || *self.stop.borrow() {
            return Err("run interrupted".into());
        }
        if !needs_approval(mode, name) || target.is_some_and(|t| t.read_only()) {
            return Ok(None);
        }
        let session_target = target.filter(|_| self.session.is_some()).cloned();
        if let (Some(session), Some(target)) = (&self.session, &session_target)
            && state.session_grants.iter().any(|grant| {
                grant.scope == self.scope.key()
                    && grant.conversation == self.cid
                    && grant.mission == self.ctx.mission_id
                    && &grant.native_session == session
                    && grant.mode == mode
                    && &grant.target == target
            })
        {
            drop(tx);
            drop(state);
            self.events.on_tool_session_approved(ordinal);
            return Ok(None);
        }
        let id = Uuid::new_v4().to_string();
        // Exact targets were bounded/validated by the supervisor. A preview of
        // content is explicitly labelled; it is never the identity of the action.
        let field = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_owned);
        let excerpt = |s: String| {
            let mut chars = s.chars();
            let mut p: String = chars.by_ref().take(2048).collect();
            if chars.next().is_some() {
                p.push_str("… [preview truncated]");
            }
            p
        };
        let summary = match name {
            "hashline_edit" => "Apply anchored hashline edit".into(),
            "apply_patch" => "Apply multi-file patch".into(),
            "script.manage" => format!(
                "{} {}",
                field("action").unwrap_or_default(),
                field("script_id").unwrap_or_default()
            ),
            _ => format!("One {name} call under {}", mode_key(mode)),
        };
        let diff_preview = match name {
            "write" => field("content").map(|s| excerpt(Value::String(s).to_string())),
            "edit" => Some(excerpt(args.get("edits").unwrap_or(args).to_string())),
            "hashline_edit" | "apply_patch" => field("input").map(excerpt),
            _ => None,
        };
        let card = Card {
            approval_id: id.clone(),
            scope: self.scope.to_protocol(),
            conversation_id: self.cid.clone(),
            turn_id: self.turn.clone(),
            script_id: self.script.clone(),
            tool_name: name.into(),
            title: format!("Allow {name}?"),
            summary,
            project: target
                .map(|t| t.project_id.clone())
                .or_else(|| field("project")),
            command: target.map(|t| t.description()),
            cwd: target.map(|t| t.alias.clone()).or_else(|| field("cwd")),
            path: target_label(name, args).map(|s| {
                let mut chars = s.chars();
                let mut out: String = chars.by_ref().take(256).collect();
                if chars.next().is_some() {
                    out.push('…');
                }
                out
            }),
            diff_preview,
            paused_line: line,
            current_mode: Some(mode_key(mode).into()),
            can_switch_mode: self.ctx.can_switch_mode && self.ctx.mode_switcher.is_some(),
            can_approve_for_session: session_target.is_some(),
            status: Status::Pending,
            created_ms: activity::now(),
        };
        if !ledger::offer(&mut tx, &card, ordinal)
            .await
            .map_err(db_err)?
        {
            return Err("script no longer active".into());
        }
        tx.commit().await.map_err(db_err)?;
        let (answer, rx) = oneshot::channel();
        let p = Arc::new(Pending {
            lease: self.clone(),
            ordinal,
            id: id.clone(),
            issued_mode: mode,
            composer_mode: Mutex::new(None),
            session_target,
            answer: Mutex::new(Some(answer)),
            claimed: AtomicBool::new(false),
            abandoned: AtomicBool::new(false),
            stop,
        });
        state.pending.insert(id, p.clone());
        // Publish before allowing the competing HTTP decision to settle.
        self.notify_script(&mut db).await;
        self.events.on_approval_pending(card, ordinal);
        Ok(Some(Wait {
            p,
            rx,
            retired: false,
        }))
    }
}
impl Pending {
    fn stopped(&self) -> bool {
        self.abandoned.load(Ordering::Acquire) || *self.stop.borrow() || *self.lease.stop.borrow()
    }
    async fn clear_sqlx(&self, db: &mut SqliteConnection) -> sqlx::Result<()> {
        ledger::clear_pause(db, &self.lease.script).await?;
        ledger::set_pending(
            db,
            self.lease.scope.key(),
            &self.lease.turn,
            self.ordinal,
            false,
        )
        .await
    }

    async fn complete(&self, s: Status, out: DecisionResult) {
        self.lease.events.on_approval_resolved(&self.id, s);
        if let Ok(mut db) = self.lease.ctx.broker.connect().await {
            self.lease.notify_script(&mut db).await;
        }
        if let Some(tx) = self.answer.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tx.send(out);
        }
    }
}
pub(crate) fn router(root: PathBuf) -> Router {
    Router::new()
        .route(
            &format!(
                "{}/{{approval_id}}",
                sakti_protocol::CODEMODE_APPROVALS_PATH
            ),
            post(decide),
        )
        .layer(DefaultBodyLimit::max(32 * 1024))
        .with_state(ApprovalBroker::open(root))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictDecision {
    decision: Decision,
    note: Option<String>,
    mode: Option<String>,
}

async fn decide(
    State(broker): State<Arc<ApprovalBroker>>,
    path: Result<Path<String>, PathRejection>,
    headers: HeaderMap,
    body: Result<Bytes, axum::extract::rejection::BytesRejection>,
) -> Response {
    let no_store = [(header::CACHE_CONTROL, "no-store")];
    let err = |s| (s, no_store.clone()).into_response();
    let Ok(Path(id)) = path else {
        return err(StatusCode::BAD_REQUEST);
    };
    if headers.get_all(header::CONTENT_TYPE).iter().count() != 1
        || headers
            .get(header::CONTENT_TYPE)
            .and_then(|s| s.to_str().ok())
            .is_none_or(|s| !s.eq_ignore_ascii_case("application/json"))
    {
        return err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let Ok(raw) = body else {
        return err(StatusCode::PAYLOAD_TOO_LARGE);
    };
    let Ok(req) = serde_json::from_slice::<StrictDecision>(&raw) else {
        return err(StatusCode::BAD_REQUEST);
    };
    if Uuid::parse_str(&id).is_err() {
        return err(StatusCode::BAD_REQUEST);
    }
    let req = DecisionRequest {
        decision: req.decision,
        note: req.note,
        mode: req.mode,
    };
    if req
        .note
        .as_ref()
        .is_some_and(|n| req.decision != Decision::Deny || n.len() > 4096)
        || (req.decision == Decision::SwitchMode) != req.mode.is_some()
        || req.mode.as_deref().is_some_and(|m| parse_mode(m).is_none())
    {
        return err(StatusCode::BAD_REQUEST);
    }
    // Complete accepted decisions even if the HTTP client disconnects.
    let decision_id = id.clone();
    let result = tokio::spawn(async move { decide_inner(&broker, &decision_id, &req).await })
        .await
        .unwrap_or(Err(StatusCode::INTERNAL_SERVER_ERROR));
    match result {
        Ok(status) => (
            no_store,
            Json(ApprovalDecisionResponse {
                approval_id: id,
                status,
            }),
        )
            .into_response(),
        Err(code) => err(code),
    }
}
async fn decide_inner(
    b: &ApprovalBroker,
    id: &str,
    req: &DecisionRequest,
) -> Result<Status, StatusCode> {
    let bad = StatusCode::INTERNAL_SERVER_ERROR;
    let conflict = StatusCode::CONFLICT;
    let p = {
        let mut state = b.state.lock().await;
        let mut db = b.connect().await.map_err(|_| bad)?;
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|_| bad)?;
        let card = ledger::get(&mut tx, id)
            .await
            .map_err(|_| bad)?
            .ok_or(StatusCode::NOT_FOUND)?;
        if card.status != Status::Pending {
            return Err(conflict);
        }
        let Some(p) = state.pending.get(id).cloned() else {
            ledger::interrupt(&mut tx, id, activity::now())
                .await
                .map_err(|_| bad)?;
            ledger::clear_pause(&mut tx, &card.script_id)
                .await
                .map_err(|_| bad)?;
            sqlx::query(
                "UPDATE conversation_tool_calls SET pending_approval=0
                        WHERE scope=? AND turn_id=? AND parent_script_id=? AND pending_approval=1",
            )
            .bind(&card.scope)
            .bind(&card.turn_id)
            .bind(&card.script_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| bad)?;
            tx.commit().await.map_err(|_| bad)?;
            return Err(conflict);
        };
        let current = p
            .lease
            .ctx
            .persisted_mode(&mut tx, p.lease.scope)
            .await
            .map_err(|_| conflict)?;
        let composer_mode = *p.composer_mode.lock().unwrap_or_else(|e| e.into_inner());
        if p.stopped() {
            return Err(conflict);
        }
        if current != p.issued_mode {
            if composer_mode != Some(current) {
                if narrower(p.issued_mode, current) {
                    p.lease.stop.send_replace(true);
                }
                return Err(conflict);
            }
            if req.decision == Decision::SwitchMode {
                return Err(conflict);
            }
        }
        if req.decision == Decision::SwitchMode && !card.can_switch_mode {
            return Err(StatusCode::BAD_REQUEST);
        }
        if req.decision == Decision::SwitchMode {
            if p.claimed.swap(true, Ordering::AcqRel) {
                return Err(conflict);
            }
        } else if p.claimed.load(Ordering::Acquire) {
            return Err(conflict);
        }
        if req.decision != Decision::SwitchMode {
            let grant = if req.decision == Decision::ApproveForSession {
                Some(SessionGrant {
                    scope: p.lease.scope.key(),
                    conversation: p.lease.cid.clone(),
                    mission: p.lease.ctx.mission_id.clone(),
                    native_session: p.lease.session.clone().ok_or(StatusCode::BAD_REQUEST)?,
                    mode: current,
                    target: p.session_target.clone().ok_or(StatusCode::BAD_REQUEST)?,
                })
            } else {
                None
            };
            let status = ledger::resolve(&mut tx, id, req, activity::now())
                .await
                .map_err(|_| bad)?
                .ok_or(conflict)?;
            p.clear_sqlx(&mut tx).await.map_err(|_| bad)?;
            tx.commit().await.map_err(|_| bad)?;
            *p.lease.mode.lock().unwrap_or_else(|e| e.into_inner()) = current;
            state.pending.remove(id);
            let receipt = if let Some(grant) = grant {
                const MAX_SESSION_GRANTS: usize = 256;
                if state.session_grants.len() >= MAX_SESSION_GRANTS {
                    state.session_grants.pop_front();
                }
                state.session_grants.push_back(grant);
                Status::ApprovedForSession
            } else {
                status
            };
            drop(state);
            p.complete(
                receipt,
                if status == Status::Approved {
                    DecisionResult::Allow
                } else {
                    DecisionResult::Deny(req.note.clone())
                },
            )
            .await;
            return Ok(receipt);
        }
        p
    };
    let callback = p
        .lease
        .ctx
        .mode_switcher
        .clone()
        .ok_or(StatusCode::BAD_REQUEST)?;
    let mode = req
        .mode
        .as_deref()
        .and_then(parse_mode)
        .ok_or(StatusCode::BAD_REQUEST)?;
    // A disconnected browser must not cancel a partially accepted decision.
    let waiter = p.clone();
    let result = tokio::spawn(async move {
        let r = SWITCH.scope(waiter.clone(), callback(mode)).await;
        if r.is_err() {
            waiter.claimed.store(false, Ordering::Release);
        }
        r
    })
    .await
    .map_err(|_| bad)?;
    result.map_err(|_| conflict)?;
    let mut db = b.connect().await.map_err(|_| bad)?;
    let status = ledger::get(&mut db, id)
        .await
        .map_err(|_| bad)?
        .ok_or(conflict)?
        .status;
    match status {
        Status::ModeSwitched | Status::Interrupted => Ok(status),
        _ => Err(conflict),
    }
}
