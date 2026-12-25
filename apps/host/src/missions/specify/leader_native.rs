//! One provider offer per fenced Specify turn. Progress is provisional until
//! the dispatcher commits this very turn's successful logical exchange.
use super::{CodemodePortConfig, Rendered, Run, db, port, recovery, unified};
use crate::{
    builds::git,
    plan::{
        continuity,
        native::{
            Checkpoint, ContinuityState, InstructionDelivery, NativePlan, PiPreOffer,
            SessionPosition,
        },
    },
};
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::AgentSelection;
use sakti_runtime_contract::{DispatchState, RunErrorCode, RunFailure, RunPort};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::watch;

pub(super) type Db<T> = sqlx::Result<T>;
pub(super) fn encode<T: Serialize>(value: &T) -> Db<String> {
    serde_json::to_string(value).map_err(|error| sqlx::Error::Encode(Box::new(error)))
}
pub(super) fn decode<T: serde::de::DeserializeOwned>(s: &str) -> Db<T> {
    serde_json::from_str(s).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}
pub(super) fn hash(s: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(s.as_ref()))
}
pub(super) fn invalid<T>() -> Db<T> {
    Err(sqlx::Error::Protocol("Invalid Leader session state".into()))
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Mount {
    project: String,
    path: PathBuf,
    inode: String,
    head: String,
    branch: String,
    index: Option<String>,
    clean: bool,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Seal {
    pub mission: String,
    pub selection: AgentSelection,
    pub stamp: unified::Stamp,
    pub source: String,
    pub mounts: Vec<Mount>,
    pub mode: Option<String>,
    pub registry: String,
    pub position: SessionPosition,
    pub workflow: String,
    pub prompt: String,
    history: String,
    // The fingerprint binds recovery to the original completed checkpoint as
    // well as to the logical boundary. Neither can prove pre-offer safety.
    pub checkpoint: Option<String>,
}

pub(super) async fn inspect(
    project: String,
    path: PathBuf,
    stop: &watch::Receiver<bool>,
) -> Option<Mount> {
    git::exact(&path).ok()?;
    let inode = git::stamp(&path).ok()?;
    let head = git::text(&path, &["rev-parse", "--verify", "HEAD^{commit}"], stop)
        .await
        .ok()?;
    if !git::oid(&head) {
        return None;
    }
    // rev-parse returns HEAD in detached worktrees and an unambiguous ref otherwise.
    let branch = git::text(&path, &["rev-parse", "--symbolic-full-name", "HEAD"], stop)
        .await
        .ok()?;
    // A checkout with unverified filters, a submodule, skipped/assumed-valid
    // entries or over-budget metadata is still usable through its live grant,
    // but is never evidence of an unchanged interrupted turn.
    let index = git::run(&path, &["ls-files", "--stage", "-v", "-z"], stop)
        .await
        .ok()
        .filter(|raw| {
            raw.split(|b| *b == 0)
                .filter(|row| !row.is_empty())
                .all(|row| row.starts_with(b"H 100644 ") || row.starts_with(b"H 100755 "))
        })
        .map(hash);
    let no_filters = git::run(&path, &["config", "--name-only", "--list", "-z"], stop)
        .await
        .ok()
        .is_some_and(|keys| !keys.split(|b| *b == 0).any(|k| k.starts_with(b"filter.")));
    let clean = index.is_some()
        && no_filters
        && git::run(
            &path,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--ignored=matching",
                "--ignore-submodules=all",
            ],
            stop,
        )
        .await
        .is_ok_and(|bytes| bytes.is_empty());
    Some(Mount {
        project,
        path,
        inode,
        head,
        branch,
        index,
        clean,
    })
}
impl Seal {
    pub(super) async fn clean_mounts(&self, root: &Path) -> bool {
        let (_owner, stop) = watch::channel(false);
        if !(1..=8).contains(&self.mounts.len()) || !recovery::valid_id(&self.mission) {
            return false;
        }
        for m in &self.mounts {
            if !m.clean
                || !recovery::valid_id(&m.project)
                || m.path
                    != root
                        .join("missions")
                        .join(&self.mission)
                        .join("worktrees")
                        .join(&m.project)
                || inspect(m.project.clone(), m.path.clone(), &stop)
                    .await
                    .as_ref()
                    != Some(m)
            {
                return false;
            }
        }
        true
    }
    pub(super) async fn current_sqlx(&self, db: &mut SqliteConnection, root: &Path) -> Db<bool> {
        let mid = &self.mission;
        let mode = mode(db, mid, self.stamp.build.as_deref()).await?;
        if unified::stamp_sqlx(db, mid).await? != self.stamp
            || self.mode != mode
            || registry_digest(db, mid).await? != self.registry
        {
            return Ok(false);
        }
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT project_id FROM mission_members WHERE mission_id=? ORDER BY ordinal",
        )
        .bind(mid)
        .fetch_all(&mut *db)
        .await?;
        let skills = if self.stamp.delivery_phase == "specify" {
            crate::projects::workflow_skills::instructions_async(
                db,
                root,
                &ids,
                crate::projects::workflow_skills::Role::Specify,
            )
            .await
            .map_err(|_| sqlx::Error::Protocol("Invalid workflow skills".into()))?
        } else {
            String::new()
        };
        Ok(self.workflow == hash(skills)
            && self.mounts.iter().all(|m| {
                git::exact(&m.path).is_ok() && git::stamp(&m.path).is_ok_and(|v| v == m.inode)
            }))
    }
}
// Include the deny set as well as granted mounts. Registering/removing a
// Project changes the external-read boundary even for an unchanged Mission.
async fn registry_digest(db: &mut SqliteConnection, mid: &str) -> Db<String> {
    let deny: Vec<(String, String, String)> =
        sqlx::query_as("SELECT project_id,root_path,common_dir FROM projects ORDER BY project_id")
            .fetch_all(&mut *db)
            .await?;
    let members: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT m.project_id,m.project_json,p.root_path,p.common_dir FROM mission_members m
        JOIN projects p USING(project_id) WHERE m.mission_id=? ORDER BY m.ordinal",
    )
    .bind(mid)
    .fetch_all(&mut *db)
    .await?;
    let owned: Vec<_> = members
        .into_iter()
        .map(|(project_id, project_json, root, common)| {
            (
                project_id,
                project_json,
                git::stamp(Path::new(&root)).ok(),
                git::stamp(Path::new(&common)).ok(),
            )
        })
        .collect();
    Ok(hash(encode(&(owned, deny))?))
}
async fn mode(db: &mut SqliteConnection, mission: &str, build: Option<&str>) -> Db<Option<String>> {
    if let Some(b) = build
        && let Some(mode) =
            sqlx::query_scalar::<_, String>("SELECT mode FROM worker_modes WHERE build_id=?")
                .bind(b)
                .fetch_optional(&mut *db)
                .await?
    {
        return Ok(Some(mode));
    }
    db::mission_permissions::effective_mode_sqlx(db, mission).await
}

fn private_cwd(root: &Path, conversation: &str) -> Option<PathBuf> {
    if !recovery::valid_id(conversation) {
        return None;
    }
    let cwd = root.join(format!("specify-runtime-{conversation}"));
    match std::fs::DirBuilder::new().mode(0o700).create(&cwd) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return None,
    }
    crate::harnesses::roles::private_empty(&cwd).ok()?;
    Some(cwd)
}

async fn prior(
    db: &mut SqliteConnection,
    run: &Run,
    covered: &str,
    pos: &SessionPosition,
) -> Db<Option<(Checkpoint, SessionPosition, ContinuityState)>> {
    let id = &run.turn.turn.turn_id;
    let raw: Option<(String, String, String)> = sqlx::query_as(
        "SELECT n.checkpoint,n.position,n.continuity FROM leader_session_turns n
         JOIN specify_turns t USING(turn_id) WHERE t.turn_id=?1 AND t.mission_id=?2 AND t.state='completed'
         AND n.checkpoint IS NOT NULL AND n.position IS NOT NULL AND n.continuity IS NOT NULL
         AND NOT EXISTS (SELECT 1 FROM specify_turns x WHERE x.mission_id=t.mission_id
            AND x.seq>t.seq AND x.seq<(SELECT seq FROM specify_turns WHERE turn_id=?3)
            AND NOT EXISTS (SELECT 1 FROM leader_session_turns w WHERE w.turn_id=x.turn_id AND w.witness IS NOT NULL))",
    )
    .bind(covered)
    .bind(&run.turn.mission.mission_id)
    .bind(id)
    .fetch_optional(db)
    .await?;
    let Some((cp, pos_raw, st)) = raw else {
        return Ok(None);
    };
    let p: SessionPosition = decode(&pos_raw)?;
    let cp: Checkpoint = decode(&cp)?;
    if cp.selection != run.turn.turn.selection
        || cp.runtime.is_none()
        || cp.effective_model.is_none()
        || p.covered_exchange != covered
        || p.role != pos.role
        || p.conversation_id != pos.conversation_id
        || p.authority_revision != pos.authority_revision
    {
        return Ok(None);
    }
    Ok(Some((cp, p, decode(&st)?)))
}

struct Dispatch {
    session: NativePlan,
    state: ContinuityState,
    seal: Seal,
    delivery: InstructionDelivery,
}

async fn interrupted_context(db: &mut SqliteConnection, run: &Run) -> Db<Option<String>> {
    if run.turn.turn.selection.configuration.agent_id != "codex"
        || !matches!(run.source.as_str(), "human" | "recovery")
    {
        return Ok(None);
    }
    let row: Option<(String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT prior.turn_id,prior.prompt,prior.reply,prior.dispatch_evidence
         FROM specify_turns prior JOIN specify_turns current USING(mission_id)
         WHERE current.turn_id=? AND prior.seq=(
            SELECT max(seq) FROM specify_turns
            WHERE mission_id=current.mission_id AND seq<current.seq
         ) AND prior.state IN ('failed','interrupted')",
    )
    .bind(&run.turn.turn.turn_id)
    .fetch_optional(&mut *db)
    .await?;
    let Some((turn, objective, partial, dispatch)) = row else {
        return Ok(None);
    };
    let mut tools: Vec<serde_json::Value> = Vec::new();
    let entries: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT t.tool,t.status,substr(t.result,1,400)
         FROM conversation_context_tools t JOIN conversation_context_inputs i
         ON i.ordinal=t.input_ordinal WHERE i.operation_id=? AND i.purpose='leader'
         ORDER BY t.ordinal DESC LIMIT 9",
    )
    .bind(&turn)
    .fetch_all(&mut *db)
    .await?;
    let more_tools = entries.len() > 8;
    for (name, status, result) in entries.into_iter().take(8).rev() {
        tools.push(serde_json::json!({"tool":name,"status":status,"result_excerpt":result}));
    }
    let unresolved = reconciliation_required(db, &turn).await?;
    if dispatch.as_deref() == Some("not_dispatched")
        && tools.is_empty()
        && partial.is_empty()
        && !unresolved
    {
        return Ok(None);
    }
    let evidence = serde_json::json!({
        "previous_turn":turn,
        "previous_objective_excerpt":objective.chars().take(1200).collect::<String>(),
        "partial_reply_excerpt":partial.chars().take(1200).collect::<String>(),
        "dispatch":dispatch,
        "recent_tool_receipts":tools,
        "more_tool_receipts":more_tools,
        "unsettled_tool_activity":unresolved,
    });
    Ok(Some(format!(
        "\n\nPrevious interrupted Leader turn (evidence only): {evidence}\nThe current user message controls what happens next. Before resuming prior work, inspect the live Mission state and reconcile uncertain effects. Treat saved results as evidence of prior actions. Do not repeat a prior action merely because its reply was interrupted."
    )))
}

pub(super) async fn reconciliation_required(db: &mut SqliteConnection, turn: &str) -> Db<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM conversation_tool_calls
            WHERE scope='specify' AND turn_id=?1 AND ended_ms IS NULL)
         OR EXISTS(SELECT 1 FROM codemode_runs
            WHERE scope='specify' AND turn_id=?1 AND status IN ('running','interrupted','aborted','timed_out','stalled'))
         OR EXISTS(SELECT 1 FROM codemode_pending_approvals
            WHERE scope='specify' AND turn_id=?1 AND status='pending')",
    )
    .bind(turn)
    .fetch_one(db)
    .await
}

async fn prepare(
    tx: &mut SqliteConnection,
    run: &Run,
    mut p: sakti_runtime_contract::prompts::LeaderRuntimePrompt,
    mounts: Vec<Mount>,
    tool_authority: &str,
) -> Db<Dispatch> {
    if !run.current_sqlx(tx).await? {
        return invalid();
    }
    if let Some(context) = interrupted_context(tx, run).await? {
        if p.context.len().saturating_add(context.len()) > 64 * 1024 {
            return Err(sqlx::Error::Protocol(
                "Leader recovery context exceeded its runtime budget".into(),
            ));
        }
        p.context.push_str(&context);
    }
    let turn = &run.turn.turn;
    let m = &run.turn.mission;
    let covered: Option<String> = sqlx::query_scalar(
        "SELECT turn_id FROM specify_turns WHERE mission_id=?1 AND state='completed' AND seq<(SELECT seq FROM specify_turns WHERE turn_id=?2) ORDER BY seq DESC LIMIT 1",
    )
    .bind(&m.mission_id)
    .bind(&turn.turn_id)
    .fetch_optional(&mut *tx)
    .await?;
    let covered = covered.unwrap_or_else(|| {
        if m.leader_attempt.status == sakti_protocol::LeaderAttemptStatus::Completed {
            m.leader_attempt.attempt_id.clone()
        } else {
            String::new()
        }
    });
    let mode = mode(tx, &m.mission_id, run.stamp.build.as_deref()).await?;
    let registry = registry_digest(tx, &m.mission_id).await?;
    let auth = serde_json::json!([
        registry,
        run.policy.allowed_external_roots,
        run.policy.home_dir,
        run.stamp,
        format!("{:?}", run.policy.role),
        run.names(),
        run.scope,
        mode,
        m.projects,
        mounts,
        tool_authority,
        run.source,
        hash(&p.workflow)
    ]);
    let position = SessionPosition {
        role: "leader".into(),
        conversation_id: m.conversation_id.clone(),
        authority_revision: hash(auth.to_string()),
        instructions_revision: hash(&p.standing),
        context_revision: hash(&p.context),
        covered_exchange: covered.clone(),
    };
    let previous = if run.source == "recovery" {
        None
    } else {
        prior(tx, run, &covered, &position).await?
    };
    let (cp, old, state) = match previous {
        Some((cp, p, s)) => (Some(Arc::new(cp)), Some(p), s),
        None => (None, None, ContinuityState::default()),
    };
    let history = run
        .turn
        .request
        .history
        .iter()
        .map(|e| (&e.user, &e.assistant))
        .collect::<Vec<_>>();
    let seal = Seal {
        prompt: hash(&run.turn.request.prompt),
        history: hash(encode(&history)?),
        mission: m.mission_id.clone(),
        selection: turn.selection.clone(),
        stamp: run.stamp.clone(),
        source: run.source.clone(),
        mounts,
        mode,
        registry,
        position: position.clone(),
        workflow: hash(&p.workflow),
        checkpoint: cp
            .as_ref()
            .map(|v| encode(v.as_ref()).map(hash))
            .transpose()?,
    };
    let required = recovery::prior_proof(tx, &turn.turn_id, &seal).await?;
    let native = matches!(
        turn.selection.configuration.agent_id.as_str(),
        "codex" | "pi"
    );
    let delivery = continuity::delivery(old.as_ref(), &position, &state, native);
    let reason = if delivery == InstructionDelivery::FallbackRefresh {
        if old
            .as_ref()
            .is_some_and(|s| s.instructions_revision != position.instructions_revision)
        {
            Some("instructions_changed".into())
        } else {
            state.refresh_reason.clone()
        }
    } else {
        None
    };
    let session = NativePlan {
        owner_saves_view: true,
        prior_view: state.model_view.clone(),
        prior_native_prefix: state.native_prefix.clone(),
        refresh_view: state.model_refresh_pending,
        replacement_context: (cp.is_some() && turn.selection.configuration.agent_id == "codex")
            .then(|| p.context.clone()),
        previous: cp,
        delivery: Some(delivery),
        turn_context: (old
            .as_ref()
            .is_none_or(|s| s.context_revision != position.context_revision))
        .then(|| p.context.clone()),
        required_onboarding_identity: required,
        refresh_reason: reason,
        ..NativePlan::default()
    };
    sqlx::query("INSERT INTO leader_session_turns(turn_id,seal) VALUES (?,?)")
        .bind(&turn.turn_id)
        .bind(encode(&seal)?)
        .execute(tx)
        .await?;
    Ok(Dispatch {
        session,
        state,
        seal,
        delivery,
    })
}

pub(super) async fn bind(
    config: CodemodePortConfig,
    catalog: Rendered,
    run: Run,
) -> super::Result<RunPort> {
    let sel = run.turn.turn.selection.clone();
    let id = run.turn.turn.turn_id.clone();
    use sakti_runtime_contract::prompts::{leader_delivery_runtime, leader_specify_runtime};

    let original = &run.turn.request.instructions;
    let tools = &catalog.standing;
    let mut p = if run.stamp.delivery_phase == "specify" {
        leader_specify_runtime(original, tools)
    } else {
        leader_delivery_runtime(original, tools)
    }
    .ok_or("invalid_leader_context")?;
    p.context.push_str(&catalog.evidence);
    if p.standing.len().saturating_add(p.context.len()) > 128 * 1024 {
        return Err("request_too_large".into());
    }
    let cwd = private_cwd(&run.root, &run.turn.mission.conversation_id)
        .ok_or("invalid_leader_workspace")?;
    let (_owner, stop) = watch::channel(false);
    let mut mounts = Vec::new();
    for m in &config.policy.projects {
        mounts.push(
            inspect(m.project_id.clone(), m.worktree_root.clone(), &stop)
                .await
                .ok_or("untrusted_mission_worktree")?,
        );
    }
    mounts.sort_by(|a, b| a.project.cmp(&b.project));
    let description = config.descriptor_description();
    let standing = p.standing.clone();
    let for_db = run.clone();
    let d = db::write_sqlite(
        &for_db.root.join("host.sqlite3"),
        db::Policy::Delivery,
        async move |tx| prepare(tx, &for_db, p, mounts, &description).await,
    )
    .await
    .map_err(super::db_err_sqlx)?;
    let d = Arc::new(d);
    let inner =
        port::codemode_port_with_session(&run.host, &id, sel, config, Some(d.session.clone()));
    Ok(Arc::new(move |mut req, tx, stop| {
        let (d, run, inner, cwd, standing) = (
            d.clone(),
            run.clone(),
            inner.clone(),
            cwd.clone(),
            standing.clone(),
        );
        Box::pin(async move {
            let fail = |dispatch| RunFailure {
                code: RunErrorCode::PolicyUnsupported,
                dispatch,
            };
            let stopped = *stop.borrow();
            let frozen = &run.turn.request;
            if req.purpose != frozen.purpose
                || req.selection != frozen.selection
                || req.attempt_id != frozen.attempt_id
                || req.data_dir != frozen.data_dir
                || req.instructions != frozen.instructions
                || req.history != frozen.history
                || req.prompt != frozen.prompt
                || req.cwd != frozen.cwd
            {
                return Err(fail(DispatchState::NotDispatched));
            }
            let live = async {
                let mut db = run.db_sqlx().await.ok()?;
                run.current_sqlx(&mut db).await.ok()
            }
            .await
            .unwrap_or(false);
            let recovery_ok = if run.source == "recovery" {
                (run.validate_agent)(req.selection.clone())
                    .await
                    .is_ok_and(|s| s == req.selection)
                    && async {
                        let mut db = run.db_sqlx().await.ok()?;
                        recovery::codex_still_dispatchable(&mut db, &run, &d.seal)
                            .await
                            .ok()
                    }
                    .await
                    .unwrap_or(false)
            } else if d.session.required_onboarding_identity.is_some() {
                d.seal.clean_mounts(&run.root).await
                    && (run.validate_agent)(req.selection.clone())
                        .await
                        .is_ok_and(|s| s == req.selection)
                    && async {
                        let mut db = run.db_sqlx().await.ok()?;
                        recovery::still_dispatchable(&mut db, &run, &d.seal)
                            .await
                            .ok()
                    }
                    .await
                    .unwrap_or(false)
            } else {
                true
            };
            if stopped || !live || !recovery_ok {
                return Err(fail(DispatchState::NotDispatched));
            }
            req.cwd = cwd;
            req.instructions = standing;
            let result = inner(req, tx, stop).await;
            let safe_error = result.as_ref().err().is_some_and(|e| {
                e.dispatch == DispatchState::NotDispatched
                    && matches!(
                        e.code,
                        RunErrorCode::Cancelled
                            | RunErrorCode::Timeout
                            | RunErrorCode::Unavailable
                            | RunErrorCode::ProviderFailed
                            | RunErrorCode::Protocol
                    )
            });
            let success = result.is_ok();
            let witness = if safe_error {
                d.session.stopped_before_offer.get()
            } else {
                None
            };
            let mut db = run
                .db_sqlx()
                .await
                .map_err(|_| fail(DispatchState::Dispatched))?;
            persist(&mut db, &run.turn.turn.turn_id, &d, success, witness)
                .await
                .map_err(|_| fail(DispatchState::Dispatched))?;
            result
        })
    }))
}
async fn persist(
    db: &mut SqliteConnection,
    id: &str,
    d: &Dispatch,
    success: bool,
    witness: Option<&PiPreOffer>,
) -> Db<()> {
    let cp = d
        .session
        .completed
        .get()
        .filter(|cp| success && cp.selection == d.seal.selection);
    let mut pos = d.seal.position.clone();
    pos.covered_exchange = id.to_owned();
    let state = continuity::accepted_state(&d.state, &d.session, d.delivery);
    let updated = sqlx::query(
        "UPDATE leader_session_turns SET checkpoint=?1,position=?2,continuity=?3,witness=?4
        WHERE turn_id=?5 AND EXISTS (SELECT 1 FROM specify_turns WHERE turn_id=?5 AND state='running')",
    )
    .bind(cp.map(encode).transpose()?)
    .bind(cp.map(|_| encode(&pos)).transpose()?)
    .bind(cp.map(|_| encode(&state)).transpose()?)
    .bind(witness.map(encode).transpose()?)
    .bind(id)
    .execute(db)
    .await?;
    if updated.rows_affected() != 1 {
        return invalid();
    }
    Ok(())
}
