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
use rusqlite::{Connection, OptionalExtension, params};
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

pub(super) type Db<T> = rusqlite::Result<T>;
pub(super) fn encode<T: Serialize>(value: &T) -> Db<String> {
    serde_json::to_string(value).map_err(|_| rusqlite::Error::InvalidQuery)
}
pub(super) fn decode<T: serde::de::DeserializeOwned>(s: &str) -> Db<T> {
    serde_json::from_str(s).map_err(|_| rusqlite::Error::InvalidQuery)
}
pub(super) fn hash(s: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(s.as_ref()))
}
pub(super) fn invalid<T>() -> Db<T> {
    Err(rusqlite::Error::InvalidQuery)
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
    pub(super) fn current(&self, db: &Connection, root: &Path) -> Db<bool> {
        let mid = &self.mission;
        let mode = mode(db, mid, self.stamp.build.as_deref())?;
        if unified::stamp(db, mid)? != self.stamp
            || self.mode != mode
            || registry_digest(db, mid)? != self.registry
        {
            return Ok(false);
        }
        let mut s = db.prepare(
            "SELECT project_id FROM mission_members WHERE mission_id=? ORDER BY ordinal",
        )?;
        let ids = s
            .query_map([mid], |r| r.get::<_, String>(0))?
            .collect::<Db<Vec<_>>>()?;
        let skills = if self.stamp.delivery_phase == "specify" {
            crate::projects::workflow_skills::instructions(
                db,
                root,
                &ids,
                crate::projects::workflow_skills::Role::Specify,
            )
            .map_err(|_| rusqlite::Error::InvalidQuery)?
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
fn registry_digest(c: &Connection, mid: &str) -> Db<String> {
    let mut all =
        c.prepare("SELECT project_id,root_path,common_dir FROM projects ORDER BY project_id")?;
    let deny = all
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<Db<Vec<_>>>()?;
    let mut members = c.prepare(
        "SELECT m.project_id,m.project_json,p.root_path,p.common_dir FROM mission_members m
        JOIN projects p USING(project_id) WHERE m.mission_id=? ORDER BY m.ordinal",
    )?;
    let owned = members
        .query_map([mid], |r| {
            let root: String = r.get(2)?;
            let common: String = r.get(3)?;
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                git::stamp(Path::new(&root)).ok(),
                git::stamp(Path::new(&common)).ok(),
            ))
        })?
        .collect::<Db<Vec<_>>>()?;
    Ok(hash(encode(&(owned, deny))?))
}
fn mode(c: &Connection, mission: &str, build: Option<&str>) -> Db<Option<String>> {
    if let Some(b) = build
        && let Some(mode) = c
            .query_row("SELECT mode FROM worker_modes WHERE build_id=?", [b], |r| {
                r.get(0)
            })
            .optional()?
    {
        return Ok(Some(mode));
    }
    db::mission_permissions::initial_mode(c, mission)
}

struct InputParts {
    standing: String,
    context: String,
    workflow: String,
}
fn parts(original: &str, catalog: &str, phase: &str) -> Option<InputParts> {
    // Only Host-authored boundaries: JSON values in the evidence cannot inject
    // literal newlines. Don't search untrusted text for instructions to execute.
    let marker = if phase == "specify" {
        "\n\nApproved brief (including evidence references): "
    } else {
        "\nMission: "
    };
    let (headed, tail) = original.split_once(marker)?;
    let skill_marker = "\n\nRequired Project skills, loaded by Sakti.";
    let (snapshot, workflow) = if let Some(n) = tail.find(skill_marker) {
        tail.split_at(n)
    } else {
        (tail, "")
    };
    let standing = headed.replacen("This turn is discussion-only. Do not invoke tools or change Mission state.",
        "Use only the phase-specific Host bindings listed below; chat cannot authorize a transition.", 1);
    Some(InputParts {
        standing: format!("{standing}{workflow}\n{catalog}"),
        context: format!("{}{snapshot}", marker.trim_start()),
        workflow: hash(workflow),
    })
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

fn prior(
    c: &Connection,
    run: &Run,
    covered: &str,
    pos: &SessionPosition,
) -> Db<Option<(Checkpoint, SessionPosition, ContinuityState)>> {
    let id = &run.turn.turn.turn_id;
    let raw = c.query_row(
        "SELECT n.checkpoint,n.position,n.continuity FROM leader_session_turns n
         JOIN specify_turns t USING(turn_id) WHERE t.turn_id=?1 AND t.mission_id=?2 AND t.state='completed'
         AND n.checkpoint IS NOT NULL AND n.position IS NOT NULL AND n.continuity IS NOT NULL
         AND NOT EXISTS (SELECT 1 FROM specify_turns x WHERE x.mission_id=t.mission_id
            AND x.seq>t.seq AND x.seq<(SELECT seq FROM specify_turns WHERE turn_id=?3)
            AND NOT EXISTS (SELECT 1 FROM leader_session_turns w WHERE w.turn_id=x.turn_id AND w.witness IS NOT NULL))",
        params![covered, run.turn.mission.mission_id, id], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))).optional()?;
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
fn prepare(
    c: &mut Connection,
    run: &Run,
    p: &InputParts,
    mounts: Vec<Mount>,
    tool_authority: &str,
) -> Db<Dispatch> {
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if !run.current(&tx)? {
        return invalid();
    }
    let turn = &run.turn.turn;
    let m = &run.turn.mission;
    let covered: Option<String>=tx.query_row("SELECT turn_id FROM specify_turns WHERE mission_id=?1 AND state='completed' AND seq<(SELECT seq FROM specify_turns WHERE turn_id=?2) ORDER BY seq DESC LIMIT 1",
        params![m.mission_id,turn.turn_id],|r|r.get(0)).optional()?;
    let covered = covered.unwrap_or_else(|| {
        if m.leader_attempt.status == sakti_protocol::LeaderAttemptStatus::Completed {
            m.leader_attempt.attempt_id.clone()
        } else {
            String::new()
        }
    });
    let mode = mode(&tx, &m.mission_id, run.stamp.build.as_deref())?;
    let registry = registry_digest(&tx, &m.mission_id)?;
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
        p.workflow
    ]);
    let position = SessionPosition {
        role: "leader".into(),
        conversation_id: m.conversation_id.clone(),
        authority_revision: hash(auth.to_string()),
        instructions_revision: hash(&p.standing),
        context_revision: hash(&p.context),
        covered_exchange: covered.clone(),
    };
    let previous = prior(&tx, run, &covered, &position)?;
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
        workflow: p.workflow.clone(),
        checkpoint: cp
            .as_ref()
            .map(|v| encode(v.as_ref()).map(hash))
            .transpose()?,
    };
    let required = recovery::prior_proof(&tx, &turn.turn_id, &seal)?;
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
    tx.execute(
        "INSERT INTO leader_session_turns(turn_id,seal) VALUES (?,?)",
        params![turn.turn_id, encode(&seal)?],
    )?;
    tx.commit()?;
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
    let mut p = parts(
        &run.turn.request.instructions,
        &catalog.standing,
        &run.stamp.delivery_phase,
    )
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
    let for_db = run.clone();
    let (d, p) = tokio::task::spawn_blocking(move || {
        let mut c = for_db.db()?;
        let d = prepare(&mut c, &for_db, &p, mounts, &description)?;
        Ok::<_, rusqlite::Error>((d, p))
    })
    .await
    .map_err(|_| "leader_state_unavailable")?
    .map_err(super::db_err)?;
    let d = Arc::new(d);
    let inner =
        port::codemode_port_with_session(&run.host, &id, sel, config, Some(d.session.clone()));
    Ok(Arc::new(move |mut req, tx, stop| {
        let (d, run, inner, cwd, standing) = (
            d.clone(),
            run.clone(),
            inner.clone(),
            cwd.clone(),
            p.standing.clone(),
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
            if stopped
                || !run.db().and_then(|c| run.current(&c)).unwrap_or(false)
                || (d.session.required_onboarding_identity.is_some()
                    && (!d.seal.clean_mounts(&run.root).await
                        || !(run.validate_agent)(req.selection.clone())
                            .await
                            .is_ok_and(|s| s == req.selection)
                        || !run
                            .db()
                            .and_then(|c| recovery::still_dispatchable(&c, &run, &d.seal))
                            .unwrap_or(false)))
            {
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
            tokio::task::spawn_blocking(move || {
                let c = run.db()?;
                let witness = if safe_error {
                    d.session.stopped_before_offer.get()
                } else {
                    None
                };
                persist(&c, &run.turn.turn.turn_id, &d, success, witness)
            })
            .await
            .map_err(|_| fail(DispatchState::Dispatched))?
            .map_err(|_| fail(DispatchState::Dispatched))?;
            result
        })
    }))
}
fn persist(
    c: &Connection,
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
    let state = continuity::next_state(
        &d.state,
        &d.session.observation.get().cloned().unwrap_or_default(),
        d.delivery,
    );
    if c.execute("UPDATE leader_session_turns SET checkpoint=?1,position=?2,continuity=?3,witness=?4
        WHERE turn_id=?5 AND EXISTS (SELECT 1 FROM specify_turns WHERE turn_id=?5 AND state='running')",
        params![cp.map(encode).transpose()?,cp.map(|_|encode(&pos)).transpose()?,cp.map(|_|encode(&state)).transpose()?,
            witness.map(encode).transpose()?,id])?!=1 {return invalid();}
    Ok(())
}
