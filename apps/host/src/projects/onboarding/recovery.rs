//! Explicit at-most-once recovery. An accepted continuation and its receipt
//! commit together *before* launch. Startup never consumes a pending request.
use super::*;
use axum::{
    extract::{DefaultBodyLimit, rejection::JsonRejection},
    http::header,
    routing::post,
};
use sakti_runtime_contract::{DispatchState, RunErrorCode as Code, RunFailure};
use std::path::Path;

const UNKNOWN: &str = "The previous prompt or a tool may have run. Review the conversation and draft; it is not safe to replay.";
const DRAFT: &str =
    "The checkout, draft, or permission changed. Review onboarding before continuing.";
const APPROVAL: &str = "An approval or integration needs attention in onboarding.";
const SELECT: &str =
    "The original runtime or model is unavailable. Check Providers before continuing.";
const STALE: &str = "This attempt is no longer the interrupted onboarding turn.";

#[derive(Deserialize, Serialize, PartialEq)]
pub(super) struct Seal {
    root: PathBuf,
    common: PathBuf,
    main_identity: (u64, u64),
    common_identity: (u64, u64),
    branch: String,
    base: String,
    draft: PathBuf,
    identity: (u64, u64),
    tree: String,
    staged: String,
    dirty: String,
    mode: PermissionMode,
    selection: AgentSelection,
    checkpoint: Option<String>,
}

impl Seal {
    pub(super) fn capture(
        s: &Session,
        repo: &GitCheckout,
        path: &Path,
        dirty: &git::Changes,
        selection: &AgentSelection,
    ) -> Option<Self> {
        use sha2::{Digest, Sha256};
        if selection.configuration.agent_id != "pi"
            || !dirty.can_commit
            || (selection.configuration.model.is_none()
                && s.pi_checkpoint
                    .as_ref()
                    .and_then(|p| p.effective_model.as_ref())
                    .is_none())
            || s.worktree_path.as_deref() != Some(path)
            || s.base_commit.as_ref() != Some(&repo.commit)
            || git::branch(repo).ok()? != s.branch
            || git::identify(repo, path).ok()?.commit != repo.commit
        {
            return None;
        }
        let identity = worktree_identity(path).ok()?;
        if s.worktree_identity != Some(identity) {
            return None;
        }
        let checkpoint = if let Some(cp) = &s.pi_checkpoint {
            if cp.selection != *selection
                || cp.vibe_session.is_some()
                || cp.runtime.is_none()
                || cp.effective_model.is_none()
            {
                return None;
            }
            Some(format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(cp).ok()?)
            ))
        } else {
            None
        };
        let mut cmd = crate::projects::git::command().ok()?;
        let index = crate::projects::git::run(
            cmd.arg("-C")
                .arg(path)
                .args(["ls-files", "--stage", "-v", "-z"]),
            &[],
            4 * 1024 * 1024,
            false,
            std::time::Instant::now() + Duration::from_secs(8),
        )
        .ok()?;
        Some(Self {
            staged: format!("{:x}", Sha256::digest(index)),
            root: repo.root.clone(),
            common: repo.common_dir.clone(),
            main_identity: worktree_identity(&repo.root).ok()?,
            common_identity: worktree_identity(&repo.common_dir).ok()?,
            branch: s.branch.clone(),
            base: repo.commit.clone(),
            draft: path.into(),
            identity,
            tree: git::worktree_diff(path, &repo.commit).ok()?.tree_oid,
            dirty: dirty.token.clone(),
            mode: s.permission_mode,
            selection: selection.clone(),
            checkpoint,
        })
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct Evidence {
    pub(super) seal: Option<Seal>,
    pub(super) witness: Option<crate::plan::native::PiPreOffer>,
    reason: String,
}

impl Evidence {
    pub(super) fn armed(seal: Option<Seal>) -> Self {
        Self {
            seal,
            witness: None,
            reason: UNKNOWN.into(),
        }
    }

    pub(super) fn finish(
        &mut self,
        failure: Option<&RunFailure>,
        witnessed: Option<crate::plan::native::PiPreOffer>,
        reason: &str,
    ) {
        let Some(err) = failure else {
            self.reason = reason.into();
            return;
        };
        self.witness = witnessed.filter(|_| {
            err.dispatch == DispatchState::NotDispatched
                && matches!(
                    err.code,
                    Code::Unavailable
                        | Code::Protocol
                        | Code::Timeout
                        | Code::ProviderFailed
                        | Code::Cancelled
                )
        });
        self.reason = match err.code {
            Code::AuthRequired => "Sign in to the original provider before continuing.",
            Code::UnsupportedConfiguration => {
                "The original model or configuration is not available."
            }
            Code::PolicyUnsupported => "The runtime cannot enforce the original tool policy.",
            Code::IndexUnavailable => "The scoped project index was unavailable before dispatch.",
            Code::ReplyTooLarge => {
                "The reply exceeded the allowed size; a new human message is needed."
            }
            _ if self.witness.is_some() => {
                "Pi stopped before receiving the prompt or gaining access to tools."
            }
            _ => UNKNOWN,
        }
        .into();
    }
}

pub(crate) use crate::db::plan::RecoveryTarget as Target;
pub(crate) type RecoveryFuture<T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = std::result::Result<T, String>> + Send>>;
pub(crate) type ListHook = Arc<dyn Fn() -> RecoveryFuture<Vec<Value>> + Send + Sync>;
pub(crate) type ResumeHook = Arc<dyn Fn(String, Target) -> RecoveryFuture<Value> + Send + Sync>;

pub(crate) fn callbacks<S, L, R>(
    owner: &S,
    list: fn(S) -> L,
    resume: fn(S, String, Target) -> R,
) -> (ListHook, ResumeHook)
where
    S: Clone + Send + Sync + 'static,
    L: std::future::Future<Output = std::result::Result<Vec<Value>, String>> + Send + 'static,
    R: std::future::Future<Output = std::result::Result<Value, String>> + Send + 'static,
{
    let l = S::clone(owner);
    let r = S::clone(owner);
    (
        Arc::new(move || Box::pin(list(l.clone()))),
        Arc::new(move |id, t| Box::pin(resume(r.clone(), id, t))),
    )
}

#[derive(Clone)]
pub(crate) struct RoleRecovery {
    pub captain_list: ListHook,
    pub captain_resume: ResumeHook,
    pub leader_list: ListHook,
    pub leader_resume: ResumeHook,
    pub worker_list: ListHook,
    pub worker_resume: ResumeHook,
    pub verify_list: ListHook,
    pub verify_resume: ResumeHook,
    pub subagent_list: ListHook,
    pub subagent_resume: ResumeHook,
    pub assessment_list: ListHook,
    pub assessment_resume: ResumeHook,
}

impl RoleRecovery {
    fn roles(&self) -> [(&'static str, &ListHook, &ResumeHook); 6] {
        [
            ("captain", &self.captain_list, &self.captain_resume),
            ("leader", &self.leader_list, &self.leader_resume),
            ("worker", &self.worker_list, &self.worker_resume),
            ("verify", &self.verify_list, &self.verify_resume),
            ("subagent", &self.subagent_list, &self.subagent_resume),
            ("assessment", &self.assessment_list, &self.assessment_resume),
        ]
    }

    fn resume_hook(&self, scope: &str) -> Option<&ResumeHook> {
        self.roles()
            .into_iter()
            .find(|(name, _, _)| *name == scope)
            .map(|(_, _, hook)| hook)
    }
}
fn valid_row(row: &Value, expected: &str) -> bool {
    // Disallow leaking a private owner's extra fields into workspace discovery.
    row.as_object().is_some_and(|fields| fields.len() == 6)
        && row["scope"] == expected
        && row["mission_id"].as_str().is_some_and(valid_id)
        && row["attempt_id"].as_str().is_some_and(valid_id)
        && row["title"].as_str().is_some_and(|s| !s.trim().is_empty())
        && match row["state"].as_str() {
            Some("resumable") => row.get("reason").is_some_and(Value::is_null),
            Some("blocked") => row["reason"].as_str().is_some_and(|s| !s.trim().is_empty()),
            _ => false,
        }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    request_id: String,
    items: Vec<Target>,
}

fn valid_id(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|u| {
        u.get_version_num() == 4 && u.get_variant() == uuid::Variant::RFC4122 && u.to_string() == id
    })
}

pub(super) fn routes() -> Router<Service> {
    Router::new()
        .route("/v1/workspace/recovery", get(list))
        .route("/v1/workspace/recovery/resume-all", post(resume))
        .layer(DefaultBodyLimit::max(32 * 1024))
}

fn response(result: Result<Value>) -> Response {
    let (status, value) = match result {
        Ok(v) => (StatusCode::OK, v),
        Err(Error::Invalid) => (
            StatusCode::BAD_REQUEST,
            json!({"message":"Invalid workspace recovery request."}),
        ),
        Err(Error::Conflict) => (
            StatusCode::CONFLICT,
            json!({"message":"This request ID belongs to a different set of attempts."}),
        ),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"message":"Recovery could not be confirmed. Retry the same request."}),
        ),
    };
    (status, [(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

fn candidate(s: &Session) -> bool {
    s.state == Phase::Failed
        && !s.stop_requested
        && (s.recovery.is_some()
            || s.restart_interrupted
            || s.notice.as_deref() == Some("Host restarted. Send a message to continue."))
}

fn has_effects(conn: &Connection, mission: &str, attempt: &str) -> Result<bool> {
    Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM codemode_runs WHERE scope='onboarding' AND conversation_id=?1 AND turn_id=?2)
        OR EXISTS(SELECT 1 FROM codemode_pending_approvals WHERE scope='onboarding' AND conversation_id=?1 AND turn_id=?2)",
        (mission, attempt), |r| r.get(0))?)
}

fn reason(conn: &Connection, root: &Path, mission: &str, s: &Session) -> Result<Option<String>> {
    if s.restart_interrupted {
        return Ok(Some(UNKNOWN.into()));
    }
    let Some(e) = &s.recovery else {
        return Ok(Some(UNKNOWN.into()));
    };
    let Some(last) = s.history.last() else {
        return Ok(Some(UNKNOWN.into()));
    };
    let approval: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM codemode_pending_approvals
        WHERE scope='onboarding' AND conversation_id=? AND turn_id=?)",
        (mission, &s.attempt),
        |r| r.get(0),
    )?;
    if approval
        || s.pending_dirty_commit.is_some()
        || s.integration_oid.is_some()
        || s.ready_payload.is_some()
    {
        return Ok(Some(APPROVAL.into()));
    }
    if last
        .selection
        .as_ref()
        .is_some_and(|sel| sel.configuration.agent_id != "pi")
    {
        return Ok(Some(
            "This runtime has no verified onboarding recovery boundary.".into(),
        ));
    }
    let Some(witness) = &e.witness else {
        return Ok(Some(e.reason.clone()));
    };
    let Some(seal) = &e.seal else {
        return Ok(Some(DRAFT.into()));
    };
    if last.selection.as_ref() != Some(&seal.selection) || seal.mode != s.permission_mode {
        return Ok(Some(DRAFT.into()));
    }
    if let Some(cp) = &s.pi_checkpoint
        && (s.position.is_none() || cp.runtime.as_deref() == Some("pi-native-rpc-v1"))
    {
        return Ok(Some(
            "This older Pi checkpoint lacks verified conversation coverage or executable identity."
                .into(),
        ));
    }
    if let Err(code) = witness.validate(root, seal.selection.configuration.model.as_deref()) {
        return Ok(Some(
            match code {
                Code::AuthRequired => {
                    "The original sign-in or provider profile changed. Review Providers."
                }
                _ => SELECT,
            }
            .into(),
        ));
    }
    if last.continuation_ids.last().or(last.turn_id.as_ref()) != Some(&s.attempt)
        || last.completed != Some(false)
        || !last.assistant.is_empty()
        || has_effects(conn, mission, &s.attempt)?
    {
        return Ok(Some(UNKNOWN.into()));
    }
    Ok(None)
}

async fn list(State(service): State<Service>) -> Response {
    let active = service
        .active
        .lock()
        .await
        .keys()
        .cloned()
        .collect::<std::collections::HashSet<_>>();
    let roles = service.role_recovery.clone();
    let rows = blocking(move || {
        let conn = db::open(service.root.join("host.sqlite3"), db::Policy::Observation)?;
        // Materialize and drop the read statement first. reason() may inspect the
        // provider's private runtime on disk; don't pin a WAL snapshot across it.
        let candidates = {
            let mut stmt = conn.prepare(
                "SELECT m.mission_id,p.project_id,p.name FROM onboarding_missions m
                 JOIN projects p USING(project_id) JOIN project_onboarding o USING(project_id)
                 WHERE json_extract(o.document,'$.state')='failed' ORDER BY m.mission_id",
            )?;
            stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut items = vec![];
        for (mission, project, name) in candidates {
            if active.contains(&project) || !valid_id(&mission) {
                continue;
            }
            let Some(s) = load(&conn, &project)? else {
                continue;
            };
            if !candidate(&s) || !valid_id(&s.attempt) {
                continue;
            }
            let blocker = reason(&conn, &service.root, &mission, &s)?;
            items.push(
                json!({"scope":"onboarding","mission_id":mission,"attempt_id":s.attempt,
                "title":if name.trim().is_empty() {"Project onboarding"} else {&name},
                "state":if blocker.is_some() {"blocked"} else {"resumable"}, "reason":blocker}),
            );
        }
        Ok(items)
    })
    .await;
    response(
        async {
            let mut items = rows?;
            if items.iter().any(|row| !valid_row(row, "onboarding")) {
                return Err(Error::Store);
            }
            if let Some(roles) = roles {
                for (role, list, _) in roles.roles() {
                    let more = list().await.map_err(|_| Error::Store)?;
                    if more.iter().any(|r| !valid_row(r, role)) {
                        return Err(Error::Store);
                    }
                    items.extend(more);
                }
            }
            items.sort_by(|a, b| a["mission_id"].as_str().cmp(&b["mission_id"].as_str()));
            if items
                .windows(2)
                .any(|p| p[0]["mission_id"] == p[1]["mission_id"])
            {
                return Err(Error::Store);
            }
            Ok(json!({"items":items}))
        }
        .await,
    )
}

async fn resume(
    State(service): State<Service>,
    body: std::result::Result<Json<Submission>, JsonRejection>,
) -> Response {
    let Ok(Json(mut sub)) = body else {
        return response(Err(Error::Invalid));
    };
    sub.items.sort_by(|a, b| a.mission_id.cmp(&b.mission_id));
    if !valid_id(&sub.request_id)
        || sub.items.is_empty()
        || sub.items.iter().any(|t| {
            (t.scope != "onboarding"
                && service
                    .role_recovery
                    .as_ref()
                    .and_then(|roles| roles.resume_hook(&t.scope))
                    .is_none())
                || !valid_id(&t.mission_id)
                || !valid_id(&t.attempt_id)
        })
        || sub
            .items
            .windows(2)
            .any(|pair| pair[0].mission_id == pair[1].mission_id)
    {
        return response(Err(Error::Invalid));
    }
    // Server-owned after the click: dropping HTTP cannot orphan the owner between
    // SQLite commit and task registration. Crash is handled by the startup fence.
    response(
        tokio::spawn(process(service, sub))
            .await
            .unwrap_or(Err(Error::Store)),
    )
}

fn db_at(service: &Service) -> Result<Connection> {
    Ok(db::open(
        service.root.join("host.sqlite3"),
        db::Policy::Delivery,
    )?)
}

async fn process(service: Service, sub: Submission) -> Result<Value> {
    let canonical = serde_json::to_string(&sub.items)?;
    let svc = service.clone();
    let id = sub.request_id.clone();
    blocking(move || {
        let mut c = db_at(&svc)?;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR IGNORE INTO workspace_recovery_requests VALUES (?,?)",
            (&id, &canonical),
        )?;
        let saved: String = tx.query_row(
            "SELECT targets FROM workspace_recovery_requests WHERE request_id=?",
            [&id],
            |r| r.get(0),
        )?;
        if saved != canonical {
            return Err(Error::Conflict);
        }
        tx.commit()?;
        Ok(())
    })
    .await?;
    let mut results = Vec::new();
    for target in sub.items {
        // Replays need not enter a role (or even have its provider available).
        // A failed callback can have committed before the transport failed.
        let saved = stored(&service, &sub.request_id, &target).await?;
        let result = if let Some(value) = saved {
            value
        } else {
            let returned = match target.scope.as_str() {
                "onboarding" => one(&service, sub.request_id.clone(), target.clone()).await?,
                scope => {
                    let hook = service
                        .role_recovery
                        .as_ref()
                        .and_then(|r| r.resume_hook(scope))
                        .ok_or(Error::Invalid)?;
                    hook(sub.request_id.clone(), target.clone())
                        .await
                        .map_err(|_| Error::Store)?
                }
            };
            // A result from the wrong registration, or an uncommitted synthetic
            // success, must not resolve the Client's persisted request.
            let durable = stored(&service, &sub.request_id, &target)
                .await?
                .ok_or(Error::Store)?;
            if returned != durable {
                return Err(Error::Store);
            }
            durable
        };
        results.push(result);
    }
    Ok(json!({"request_id":sub.request_id, "results":results}))
}

async fn stored(service: &Service, request: &str, target: &Target) -> Result<Option<Value>> {
    let root = service.root.clone();
    let request = request.to_owned();
    let target = target.clone();
    blocking(move || {
        let c = db::open(root.join("host.sqlite3"), db::Policy::Observation)?;
        receipt(&c, &request, &target)
    })
    .await
}

fn receipt(c: &Connection, id: &str, t: &Target) -> Result<Option<Value>> {
    // Scope lives in the immutable request, not the five-column legacy result.
    // Check the whole tuple even on an internal call with a cached result.
    let member: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM workspace_recovery_requests q,json_each(q.targets) j
         WHERE q.request_id=?1 AND json_extract(j.value,'$.scope')=?2
         AND json_extract(j.value,'$.mission_id')=?3 AND json_extract(j.value,'$.attempt_id')=?4)",
        (id, &t.scope, &t.mission_id, &t.attempt_id),
        |r| r.get(0),
    )?;
    if !member {
        return Err(Error::Store);
    }
    let saved = c.query_row(
        "SELECT attempt_id,outcome,reason FROM workspace_recovery_results WHERE request_id=? AND mission_id=?",
        (id, &t.mission_id),
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)),
    ).optional()?;
    let Some((attempt, outcome, reason)) = saved else {
        return Ok(None);
    };
    let valid = match outcome.as_str() {
        "resumed" => reason.is_none(),
        "blocked" | "stale" => reason.as_ref().is_some_and(|s| !s.trim().is_empty()),
        _ => false,
    };
    if attempt != t.attempt_id || !valid {
        return Err(Error::Store);
    }
    Ok(Some(
        json!({"scope":t.scope, "mission_id":t.mission_id, "attempt_id":attempt,
        "outcome":outcome, "reason":reason}),
    ))
}

async fn one(service: &Service, request: String, target: Target) -> Result<Value> {
    let svc = service.clone();
    let id = request.clone();
    let t = target.clone();
    let (cached, project, frozen) = blocking(move || {
        let c = db_at(&svc)?;
        if let Some(v) = receipt(&c, &id, &t)? {
            return Ok((Some(v), None, None));
        }
        let project: Option<String> = c
            .query_row(
                "SELECT project_id FROM onboarding_missions WHERE mission_id=?",
                [&t.mission_id],
                |r| r.get(0),
            )
            .optional()?;
        let frozen = if let Some(key) = &project
            && let Some(s) = load(&c, key)?
            && s.attempt == t.attempt_id
            && candidate(&s)
            && reason(&c, &svc.root, &t.mission_id, &s)?.is_none()
        {
            s.history.last().and_then(|e| e.selection.clone())
        } else {
            None
        };
        Ok((None, project, frozen))
    })
    .await?;
    if let Some(v) = cached {
        return Ok(v);
    }
    if *service.stop.borrow() {
        return Err(Error::Store);
    }
    let key = project.clone().unwrap_or_else(|| target.mission_id.clone());
    let _lock = project_lock(service, &key).await;
    let active = service.active.lock().await.contains_key(&key);
    let approved = match frozen {
        Some(ref sel) if sel.configuration.agent_id == "pi" && !active => {
            match selected(service, Some(sel.clone())).await {
                Ok(v) if v == *sel => Some(v),
                Err(Error::Store) => return Err(Error::Store),
                _ => None,
            }
        }
        _ => None,
    };
    let svc = service.clone();
    let mission = target.mission_id.clone();
    let (result, launchable) = blocking(move || {
        let mut c = db_at(&svc)?;
        if let Some(v) = receipt(&c, &request, &target)? {
            return Ok((v, None));
        }
        let mut prepared = None;
        let mut outcome = "stale";
        let mut message = Some(STALE.to_owned());
        if let Some(key) = project
            && !active
            && mission_id(&c, &key)?.as_ref() == Some(&target.mission_id)
            && let Some(old) = c
                .query_row(
                    "SELECT document FROM project_onboarding WHERE project_id=?",
                    [&key],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
        {
            let mut s: Session = serde_json::from_str(&old)?;
            if candidate(&s) && s.attempt == target.attempt_id {
                outcome = "blocked";
                message = reason(&c, &svc.root, &target.mission_id, &s)?;
                if message.is_none() {
                    if let Some(sel) = approved {
                        // Git inspection must not hold a SQLite write lock. The
                        // mutation lock covers this project; CAS the exact saved
                        // document and effect records in the short commit below.
                        let next = (|| {
                            let repo = checkout(&c, &key)?;
                            let mid =
                                Uuid::parse_str(&target.mission_id).map_err(|_| Error::Invalid)?;
                            let path = svc
                                .root
                                .join("onboarding-worktrees")
                                .join(&target.mission_id);
                            let prompt = s.history.last().ok_or(Error::Conflict)?.user.clone();
                            prepare_turn(
                                &c, &svc.root, &key, mid, path, repo, &mut s, sel, prompt, true,
                            )
                        })();
                        match next {
                            Ok(Next::Run(req, turn)) => prepared = Some((key, old, s, req, turn)),
                            Err(Error::Store) => return Err(Error::Store),
                            _ => message = Some(DRAFT.into()),
                        }
                    } else {
                        message = Some(SELECT.into());
                    }
                }
            }
        }
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(v) = receipt(&tx, &request, &target)? {
            return Ok((v, None));
        }
        let mut launchable = None;
        if let Some((key, old, s, req, turn)) = prepared {
            if has_effects(&tx, &target.mission_id, &target.attempt_id)? {
                message = Some(UNKNOWN.into());
            } else if mission_id(&tx, &key)?.as_ref() == Some(&target.mission_id)
                && tx.execute(
                    "UPDATE project_onboarding SET document=?1 WHERE project_id=?2 AND document=?3",
                    (serde_json::to_string(&s)?, &key, &old),
                )? == 1
            {
                launchable = Some((key, req, turn));
                outcome = "resumed";
            } else {
                outcome = "stale";
                message = Some(STALE.into());
            }
        }
        tx.execute(
            "INSERT INTO workspace_recovery_results VALUES (?,?,?,?,?)",
            (
                &request,
                &target.mission_id,
                &target.attempt_id,
                outcome,
                &message,
            ),
        )?;
        let result = receipt(&tx, &request, &target)?.ok_or(Error::Store)?;
        tx.commit()?;
        Ok((result, launchable))
    })
    .await?;
    if let Some((key, req, turn)) = launchable {
        launch(service.clone(), key, mission, *req, *turn).await;
    }
    Ok(result)
}

pub(super) async fn dispatchable(
    service: &Service,
    key: &str,
    mission: &str,
    attempt: &str,
    frozen: &AgentSelection,
) -> bool {
    // Mutations cannot change a running attempt except Cancel, which signals
    // and joins its owner. Never wait on its lock here (cancel would deadlock).
    if !selected(service, Some(frozen.clone()))
        .await
        .is_ok_and(|current| current == *frozen)
    {
        return false;
    }
    let (svc, key, mission, attempt, frozen) = (
        service.clone(),
        key.to_owned(),
        mission.to_owned(),
        attempt.to_owned(),
        frozen.clone(),
    );
    blocking(move || {
        let c = db_at(&svc)?;
        let s = load(&c, &key)?.ok_or(Error::Conflict)?;
        if mission_id(&c, &key)?.as_ref() != Some(&mission)
            || s.attempt != attempt
            || s.state != Phase::Running
            || s.stop_requested
            || s.integration_oid.is_some()
            || s.pending_dirty_commit.is_some()
            || s.ready_payload.is_some()
        {
            return Ok(false);
        }
        let Some(last) = s.history.last() else {
            return Ok(false);
        };
        if last.continuation_ids.last() != Some(&attempt)
            || last.selection.as_ref() != Some(&frozen)
            || !last.assistant.is_empty()
            || last.completed != Some(false)
        {
            return Ok(false);
        }
        for prior in last.turn_id.iter().chain(last.continuation_ids.iter()) {
            if has_effects(&c, &mission, prior)? {
                return Ok(false);
            }
        }
        let repo = checkout(&c, &key)?;
        let path = svc.root.join("onboarding-worktrees").join(&mission);
        let current = Seal::capture(&s, &repo, &path, &git::changes(&repo)?, &frozen);
        Ok(current.is_some()
            && current.as_ref() == s.recovery.as_ref().and_then(|e| e.seal.as_ref()))
    })
    .await
    .unwrap_or(false)
}
