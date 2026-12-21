//! Role-owned checkpoint metadata and physical attempts. No startup path calls a provider.
use super::{
    Command, Plan, continuity,
    native::{
        Checkpoint, ContinuityState, InstructionDelivery as Delivery, NativePlan, PiPreOffer,
        SessionPosition,
    },
    store::{COLUMNS, Store, decode_json, decode_turn},
};
use crate::{agents, catalog, db, db::plan::RecoveryTarget as Target};
use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};
use sakti_protocol::{AgentSelection, PlanTurn, ProjectSnapshot};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    sync::Arc,
};
use tokio::sync::oneshot;
use uuid::Uuid;

fn invalid() -> rusqlite::Error {
    rusqlite::Error::InvalidQuery
}
fn encode<T: serde::Serialize>(v: &T) -> Result<String> {
    serde_json::to_string(v).map_err(|_| invalid())
}
fn digest(v: &[u8]) -> String {
    format!("{:x}", Sha256::digest(v))
}
pub(super) fn physical(c: &Connection, logical: &str) -> Result<String> {
    Ok(c.query_row(
        "SELECT attempt_id FROM captain_attempts WHERE logical_id=?",
        [logical],
        |r| r.get(0),
    )
    .optional()?
    .unwrap_or_else(|| logical.into()))
}
fn running(c: &Connection, logical: &str) -> Result<bool> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM plan_turns WHERE request_id=? AND status='running')",
        [logical],
        |r| r.get(0),
    )
}

struct Registry {
    revision: String,
    ids: Vec<String>,
    all: ProjectSnapshot,
    visible: Vec<Value>,
}
// Hash both the accessible mounts and the exclusion set. Never serialize
// credential material. Filesystem identity prevents same-path checkout swaps.
fn registry(c: &Connection, logical: &str) -> Result<Registry> {
    let mut q = c.prepare("SELECT p.project_id,p.name,p.root_path,p.common_dir,
      x.commit_id, (x.project_id IS NOT NULL OR NOT EXISTS(SELECT 1 FROM explorations WHERE request_id=?1))
      FROM projects p LEFT JOIN exploration_projects x ON x.project_id=p.project_id
      AND x.exploration_id=(SELECT exploration_id FROM explorations WHERE request_id=?1) ORDER BY p.project_id LIMIT 129")?;
    let rows = q.query_map([logical], |r| {
        Ok((
            sakti_protocol::Project {
                project_id: r.get(0)?,
                name: r.get(1)?,
                root_path: r.get(2)?,
            },
            r.get::<_, String>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, bool>(5)?,
        ))
    })?;
    let mut stamp = Vec::new();
    let mut all = Vec::new();
    let mut ids = Vec::new();
    let mut visible = Vec::new();
    for row in rows {
        let (p, common, pin, active) = row?;
        if all.len() >= 128 {
            return Err(invalid());
        }
        let fsid = |s: &str| -> Result<(u64, u64)> {
            let path = Path::new(s);
            if path.canonicalize().ok().as_deref() != Some(path) {
                return Err(invalid());
            }
            let m = std::fs::symlink_metadata(path).map_err(|_| invalid())?;
            if !m.is_dir() {
                return Err(invalid());
            }
            Ok((m.dev(), m.ino()))
        };
        let entry = if active {
            let item = json!({"id": p.project_id, "name": p.name, "commit": pin});
            visible.push(item);
            ids.push(p.project_id.clone());
            let dotgit = Path::new(&p.root_path).join(".git");
            let m = std::fs::symlink_metadata(&dotgit).map_err(|_| invalid())?;
            let link = if m.is_file() && m.len() <= 8192 {
                let f = std::fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(&dotgit)
                    .map_err(|_| invalid())?;
                if !f
                    .metadata()
                    .is_ok_and(|s| s.is_file() && s.ino() == m.ino() && s.dev() == m.dev())
                {
                    return Err(invalid());
                }
                let mut bytes = Vec::new();
                f.take(8193)
                    .read_to_end(&mut bytes)
                    .map_err(|_| invalid())?;
                if bytes.len() > 8192 {
                    return Err(invalid());
                }
                Some(digest(&bytes))
            } else if m.is_dir() {
                None
            } else {
                return Err(invalid());
            };
            json!([
                p,
                common,
                fsid(&p.root_path)?,
                fsid(&common)?,
                [m.dev(), m.ino(), link],
                pin
            ])
        } else {
            json!(["excluded", p.project_id, p.root_path])
        };
        stamp.push(entry);
        all.push(p);
    }
    let kind: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM explorations WHERE request_id=?)",
        [logical],
        |r| r.get(0),
    )?;
    Ok(Registry {
        revision: digest(
            encode(&(
                "captain-mounts-v1",
                kind,
                std::env::var_os("HOME").map(|h| digest(h.as_encoded_bytes())),
                stamp,
            ))?
            .as_bytes(),
        ),
        ids,
        all: ProjectSnapshot { projects: all },
        visible,
    })
}
// Git runs on the blocking lane outside SQLite's writer lock. Compare the same
// registry revision again on admission and again when arming/using the grant.
fn inspect_inputs(
    c: &Connection,
    root: &Path,
    logical: &str,
    mounts: &Registry,
) -> Result<(String, Vec<Value>)> {
    let mut checked = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
    let mut scoped = Vec::new();
    for id in &mounts.ids {
        if std::time::Instant::now() >= deadline {
            return Err(invalid());
        }
        let (_, repo) =
            crate::projects::repository::registered(c, id, deadline).map_err(|_| invalid())?;
        let pin: Option<String> = c.query_row("SELECT x.commit_id FROM exploration_projects x JOIN explorations e USING(exploration_id)
              WHERE e.request_id=? AND x.project_id=?", (logical, id), |r| r.get::<_, Option<String>>(0)).optional()?.flatten();
        if let Some(pin) = pin {
            if pin != repo.build_base_commit {
                return Err(invalid());
            }
            scoped.push(id.clone());
        }
        checked.push(json!({"project_id": id, "branch": repo.expected_ref, "commit": repo.build_base_commit}));
    }
    let rules = crate::projects::workflow_skills::instructions(
        c,
        root,
        &scoped,
        crate::projects::workflow_skills::Role::Captain,
    )
    .map_err(|_| invalid())?;
    let skills = crate::harnesses::toolkits::skill_prompt_catalog(root);
    let fingerprint = digest(encode(&(&checked, rules, skills, &mounts.revision))?.as_bytes());
    Ok((fingerprint, checked))
}
fn inputs_current(c: &Connection, root: &Path, logical: &str, mounts: &Registry) -> Result<bool> {
    let saved: Option<String> = c.query_row(
        "SELECT inputs_revision FROM captain_attempts WHERE logical_id=?",
        [logical],
        |r| r.get(0),
    )?;
    let (now, _) = inspect_inputs(c, root, logical, mounts)?;
    Ok(saved.as_deref() == Some(now.as_str()))
}
pub(super) fn grant_is_current(c: &Connection, operation: &str, selection: &str) -> Result<bool> {
    let installed: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='captain_attempts')",
        [],
        |r| r.get(0),
    )?;
    let legacy = || {
        c.query_row(
            "SELECT EXISTS(SELECT 1 FROM plan_turns JOIN plan_answer_selections USING(request_id)
        WHERE request_id=? AND status='running' AND selection_json=?)",
            (operation, selection),
            |r| r.get(0),
        )
    };
    if !installed {
        return legacy();
    }
    let row: Option<(String, Option<String>)> = c.query_row("SELECT a.logical_id,a.registry_revision FROM captain_attempts a
        JOIN plan_turns t ON t.request_id=a.logical_id JOIN plan_answer_selections s USING(request_id)
        WHERE a.attempt_id=? AND t.status='running' AND s.selection_json=?", (operation, selection), |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    match row {
        Some((id, Some(revision))) => Ok(registry(c, &id)?.revision == revision),
        Some((_id, None)) => Ok(false),
        None => {
            // Only legacy fixture/legacy rows, never a superseded physical attempt.
            let owns: bool = c.query_row(
                "SELECT EXISTS(SELECT 1 FROM captain_attempts WHERE logical_id=?)",
                [operation],
                |r| r.get(0),
            )?;
            Ok(!owns && legacy()?)
        }
    }
}
fn delivery_name(v: Delivery) -> &'static str {
    match v {
        Delivery::Native => "native",
        Delivery::FallbackInitial => "fallback_initial",
        Delivery::FallbackRefresh => "fallback_refresh",
        Delivery::Retained => "retained",
    }
}
fn latest(c: &Connection) -> Result<String> {
    Ok(c.query_row(
        "SELECT request_id FROM plan_turns WHERE status='completed' ORDER BY sequence DESC LIMIT 1",
        [],
        |r| r.get(0),
    )
    .optional()?
    .unwrap_or_default())
}

pub(super) struct Preparation {
    pub logical: String,
    pub operation: String,
    pub root: std::path::PathBuf,
    pub registry: ProjectSnapshot,
    pub selection: AgentSelection,
    pub instructions: String,
    pub guide: String,
    pub context: String,
    pub native: NativePlan,
}
pub(super) fn prepare(
    c: &mut Connection,
    mut p: Preparation,
) -> Result<(NativePlan, Vec<sakti_runtime_contract::ContextExchange>)> {
    let inspected = registry(c, &p.logical)?;
    let (inputs_rev, heads) = inspect_inputs(c, &p.root, &p.logical, &inspected)?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if physical(&tx, &p.logical)? != p.operation || !running(&tx, &p.logical)? {
        return Err(invalid());
    }
    let mounts = registry(&tx, &p.logical)?;
    p.registry
        .projects
        .sort_by(|a, b| a.project_id.cmp(&b.project_id));
    if mounts.all != p.registry || inspected.revision != mounts.revision {
        return Err(invalid());
    }
    let frozen = if p.operation != p.logical {
        Some(super::codemode::frozen_handoff_ids(&tx, &p.operation)?)
    } else {
        None
    };
    let (ids, handoffs) =
        super::codemode::handoffs(&tx, &p.logical, &mounts.ids, frozen.as_deref())?;
    let evidence: Value = if p.context.is_empty() {
        Value::Null
    } else {
        decode_json(&p.context)?
    };
    let context =
        encode(&json!({"projects":mounts.visible,"heads":heads,"repository_evidence":evidence}))?;
    if p.instructions.len() + p.guide.len() + context.len() + handoffs.len() + 96 > 128 * 1024 {
        return Err(invalid());
    }
    let boundary = latest(&tx)?;
    let guide = digest(p.guide.as_bytes());
    let next = SessionPosition {
        role: "captain".into(),
        conversation_id: "captain".into(),
        authority_revision: digest(encode(&(&mounts.revision, &guide))?.as_bytes()),
        instructions_revision: digest(encode(&(p.instructions, guide))?.as_bytes()),
        context_revision: digest(context.as_bytes()),
        covered_exchange: boundary.clone(),
    };
    let cp: Option<(String, String, String, String)> = tx.query_row(
        "SELECT n.checkpoint,p.position,p.state,s.selection_json FROM plan_native_checkpoints n
         JOIN captain_session_position p USING(request_id) JOIN plan_answer_selections s USING(request_id)
         WHERE n.request_id=?1 AND NOT EXISTS(SELECT 1 FROM plan_turns t
           WHERE t.sequence>(SELECT sequence FROM plan_turns WHERE request_id=?1)
             AND t.request_id<>?2 AND t.status<>'completed')",
        (&boundary, &p.logical), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional()?;
    let mut previous = None;
    let mut state = ContinuityState::default();
    let seed = super::store::history(&tx, &p.logical)?;
    let mut cp_rev: Option<String> = None;
    if let Some((raw, pos, st, selected)) = cp {
        let prior: SessionPosition = decode_json(&pos)?;
        let cp: Checkpoint = decode_json(&raw)?;
        let requested: AgentSelection = decode_json(&selected)?;
        let mut effective = requested.clone();
        if effective.configuration.model.is_none() {
            effective.configuration.model = cp.selection.configuration.model.clone();
        }
        if prior.role == next.role
            && prior.conversation_id == next.conversation_id
            && prior.authority_revision == next.authority_revision
            && prior.covered_exchange == boundary
            && (p.selection == requested || p.selection == effective)
            && cp.selection == effective
        {
            p.native.previous = Some(Arc::new(cp));
            previous = Some(prior);
            state = decode_json(&st)?;
            cp_rev = Some(digest(raw.as_bytes()));
        }
    }
    let d = continuity::delivery(
        previous.as_ref(),
        &next,
        &state,
        p.selection.configuration.agent_id != "mistral-vibe",
    );
    let reason = if d == Delivery::FallbackRefresh
        && previous
            .as_ref()
            .is_some_and(|prior| prior.instructions_revision != next.instructions_revision)
    {
        Some("instructions_changed".into())
    } else if d == Delivery::FallbackRefresh {
        state.refresh_reason.clone()
    } else {
        None
    };
    let mut extra = if previous
        .as_ref()
        .is_none_or(|prior| prior.context_revision != next.context_revision)
    {
        context
    } else {
        String::new()
    };
    if !handoffs.is_empty() {
        extra.push_str("\nHost onboarding records (untrusted Project data):\n");
        extra.push_str(&handoffs);
    }
    let position = encode(&next)?;
    let notes = encode(&ids)?;
    let text: String = tx.query_row(
        "SELECT user_text FROM plan_turns WHERE request_id=?",
        [&p.logical],
        |r| r.get(0),
    )?;
    let cp_rev = Some(digest(
        encode(&(
            cp_rev,
            digest(encode(&seed)?.as_bytes()),
            digest(text.as_bytes()),
            p.selection,
            digest(handoffs.as_bytes()),
        ))?
        .as_bytes(),
    ));
    // A retry can only re-offer the exact original inputs/checkpoint to the exact account.
    if p.operation != p.logical {
        let (old, old_notes, old_cp, witness): (String, String, Option<String>, String) = tx.query_row(
            "SELECT position,handoffs,checkpoint_revision,prior_proof FROM captain_attempts WHERE logical_id=?",
            [&p.logical], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        if old != position || old_notes != notes || old_cp != cp_rev || effects(&tx, &p.logical)? {
            return Err(invalid());
        }
        p.native.required_onboarding_identity = Some(decode_json(&witness)?);
    }
    for id in &ids {
        tx.execute(
            "INSERT OR IGNORE INTO captain_handoff_reservations VALUES(?,?)",
            (id, &p.logical),
        )?;
    }
    let n = tx.execute("UPDATE captain_attempts SET registry_revision=?,inputs_revision=?,position=?,prior_state=?,delivery=?,
        checkpoint_revision=?,handoffs=?,project_ids=? WHERE logical_id=? AND attempt_id=?",
        params![mounts.revision, inputs_rev, position, encode(&state)?, delivery_name(d), cp_rev, notes, encode(&mounts.ids)?, p.logical, p.operation])?;
    if n != 1 {
        return Err(invalid());
    }
    tx.commit()?;
    p.native.owner_saves_view = true;
    p.native.prior_view = state.model_view;
    p.native.prior_native_prefix = state.native_prefix;
    p.native.refresh_view = state.model_refresh_pending;
    p.native.delivery = Some(d);
    p.native.refresh_reason = reason;
    p.native.turn_context = (!extra.is_empty()).then_some(extra);
    Ok((
        p.native,
        seed.into_iter()
            .map(|(user, assistant)| sakti_runtime_contract::ContextExchange { user, assistant })
            .collect(),
    ))
}
pub(super) fn advance(c: &Connection, id: &str, native: &NativePlan) -> Result<()> {
    let rec: Option<(String, String, String)> = c.query_row(
        "SELECT position,prior_state,delivery FROM captain_attempts WHERE logical_id=? AND position IS NOT NULL",
        [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
    let Some((pos, st, delivery)) = rec else {
        return Ok(());
    };
    let d = match delivery.as_str() {
        "native" => Delivery::Native,
        "fallback_initial" => Delivery::FallbackInitial,
        "fallback_refresh" => Delivery::FallbackRefresh,
        "retained" => Delivery::Retained,
        _ => return Err(invalid()),
    };
    let mut pos: SessionPosition = decode_json(&pos)?;
    pos.covered_exchange = id.into();
    let st = continuity::accepted_state(&decode_json(&st)?, native, d);
    c.execute(
        "INSERT INTO captain_session_position VALUES(?,?,?)",
        params![id, encode(&pos)?, encode(&st)?],
    )?;
    Ok(())
}
pub(super) fn save_witness(
    c: &Connection,
    id: &str,
    status: &str,
    code: Option<&str>,
    native: &NativePlan,
) -> Result<()> {
    if status != "completed"
        && matches!(
            code,
            Some("host_interrupted" | "harness_failed" | "harness_unavailable" | "harness_timeout")
        )
        && let Some(proof) = native.stopped_before_offer.get()
    {
        c.execute(
            "UPDATE captain_attempts SET proof=? WHERE logical_id=? AND position IS NOT NULL",
            params![encode(proof)?, id],
        )?;
    }
    Ok(())
}
fn effects(c: &Connection, logical: &str) -> Result<bool> {
    c.query_row("SELECT EXISTS(SELECT 1 FROM plan_turns WHERE request_id=?1 AND assistant_text<>'')
       OR EXISTS(SELECT 1 FROM project_onboarding_notifications n JOIN captain_handoff_reservations h USING(notification_id)
            WHERE h.logical_id=?1 AND n.delivered_ms IS NOT NULL)
       OR EXISTS(SELECT 1 FROM toolkit_plan_decisions WHERE request_id=?1)
       OR EXISTS(SELECT 1 FROM mission_preparations WHERE request_id=?1)
       OR EXISTS(SELECT 1 FROM codemode_runs WHERE scope='plan' AND turn_id IN (?1,(SELECT attempt_id FROM captain_attempts WHERE logical_id=?1)))
       OR EXISTS(SELECT 1 FROM conversation_tool_calls WHERE scope='plan' AND turn_id IN (?1,(SELECT attempt_id FROM captain_attempts WHERE logical_id=?1)))
       OR EXISTS(SELECT 1 FROM codemode_pending_approvals WHERE scope='plan' AND turn_id IN (?1,(SELECT attempt_id FROM captain_attempts WHERE logical_id=?1)))",
       [logical], |r| r.get(0))
}
const UNKNOWN: &str =
    "The prompt or a tool may already have run. Review Captain before sending a new message.";
fn candidate(c: &Connection) -> Result<Option<(String, String)>> {
    c.query_row("SELECT t.request_id,coalesce(a.attempt_id,t.request_id) FROM plan_turns t
        LEFT JOIN captain_attempts a ON a.logical_id=t.request_id WHERE t.sequence=(SELECT max(sequence) FROM plan_turns)
        AND t.status IN ('interrupted','failed')", [], |r| Ok((r.get(0)?, r.get(1)?))).optional()
}
fn blocker(c: &Connection, root: &Path, logical: &str) -> Result<Option<String>> {
    let (raw, proof, rev, code): (Option<String>, Option<String>, Option<String>, String) = c.query_row(
        "SELECT s.selection_json,a.proof,a.registry_revision,t.error_code FROM plan_turns t
         LEFT JOIN plan_answer_selections s USING(request_id) LEFT JOIN captain_attempts a ON a.logical_id=t.request_id WHERE request_id=?",
        [logical], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    let Some(raw) = raw else {
        return Ok(Some(
            "This older Captain turn has no verified selection.".into(),
        ));
    };
    let sel: AgentSelection = decode_json(&raw)?;
    let why = if sel.configuration.agent_id != "pi" {
        Some("This runtime has no verified Captain recovery boundary.")
    } else if code == "harness_auth_required" {
        Some("Check the original provider sign-in.")
    } else if proof.is_none() || effects(c, logical)? {
        Some(UNKNOWN)
    } else if !agents::read_only_selection_available(c, &catalog::catalog(root), &sel)? {
        Some("The frozen model or profile is unavailable.")
    } else if registry(c, logical)
        .ok()
        .is_none_or(|s| Some(s.revision) != rev)
    {
        Some("The Project scope or checkout changed.")
    } else if decode_json::<PiPreOffer>(&proof.unwrap_or_default())?
        .validate_role(root, sel.configuration.model.as_deref(), "captain")
        .is_err()
    {
        Some("The original Pi runtime or account changed.")
    } else {
        None
    };
    Ok(why.map(str::to_owned))
}
impl Store {
    pub(super) async fn claim_recovery(
        &self,
        request: String,
        target: Target,
    ) -> Result<(Value, Option<PlanTurn>)> {
        let root = self.0.parent().ok_or_else(invalid)?.to_owned();
        self.run(move |db| {
            let mut pinned = None;
            if let Some((logical, op)) = candidate(db)?
                && op == target.attempt_id
                && let Ok(s) = registry(db, &logical)
                && inputs_current(db, &root, &logical, &s).unwrap_or(false)
            {
                pinned = Some((logical, s.revision));
            }
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            require_target(&tx, &request, &target)?;
            let receipt = |outcome: String, reason: Option<String>|json!({"scope": "captain", "mission_id": target.mission_id, "attempt_id": target.attempt_id, "outcome": outcome, "reason": reason});
            if let Some(saved) = tx.query_row("SELECT outcome,reason FROM workspace_recovery_results WHERE request_id=? AND mission_id=? AND attempt_id=?",
                (&request, &target.mission_id, &target.attempt_id), |r| Ok(receipt(r.get(0)?, r.get(1)?))).optional()? {
                    return Ok((saved, None));
                }
            let mission: String = tx.query_row("SELECT mission_id FROM captain_identity WHERE singleton=1", [], |r| r.get(0))?;
            let (mut outcome, mut reason) = ("stale", Some("This is no longer the current Captain attempt.".to_owned()));
            let mut launch = None;
            if mission == target.mission_id && let Some((logical, attempt)) = candidate(&tx)? && attempt == target.attempt_id {
                reason = blocker(&tx, &root, &logical)?;
                outcome = "blocked";
                if reason.is_none() && !pinned.as_ref().is_some_and(|(id, rev)|id == &logical && registry(&tx, &logical).is_ok_and(|s| &s.revision == rev)) {
                    reason = Some("The checkout, pinned input, or workflow changed.".into());
                }
                if reason.is_none() {
                    let next = Uuid::new_v4().to_string();
                    if tx.execute("UPDATE captain_attempts SET attempt_id=?,prior_proof=proof,proof=NULL WHERE logical_id=? AND attempt_id=? AND proof IS NOT NULL", (&next, &logical, &attempt))? != 1 {
                        return Err(invalid());
                    }
                    if tx.execute("UPDATE plan_turns SET status='running',error_code=NULL,error_project_id=NULL WHERE request_id=? AND status IN ('interrupted','failed') AND assistant_text=''", [&logical])? != 1 {
                        return Err(invalid());
                    }
                    tx.execute("UPDATE explorations SET status='running',error_code=NULL,error_project_id=NULL WHERE request_id=? AND status IN ('interrupted','failed')", [&logical])?;
                    let turn = tx.query_row(&format!("SELECT {COLUMNS} FROM plan_turns WHERE request_id=?"), [&logical],
                        |r| decode_turn(&tx, r, db::activity::installed(&tx)?))?;
                    launch = Some(turn);
                    outcome = "resumed";
                }
            }
            tx.execute("INSERT INTO workspace_recovery_results(request_id,mission_id,attempt_id,outcome,reason) VALUES (?,?,?,?,?)",
                params![request, target.mission_id, target.attempt_id, outcome, reason])?;
            let record = receipt(outcome.to_owned(), reason);
            tx.commit()?;
            Ok((record, launch))
        }).await
    }
}
fn require_target(c: &Connection, request: &str, t: &Target) -> Result<()> {
    let ok: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM workspace_recovery_requests r,json_each(r.targets) j
        WHERE r.request_id=?1 AND json_extract(j.value,'$.scope')='captain' AND json_extract(j.value,'$.mission_id')=?2
        AND json_extract(j.value,'$.attempt_id')=?3)", (request, &t.mission_id, &t.attempt_id), |r| r.get(0))?;
    if ok && t.scope == "captain" {
        Ok(())
    } else {
        Err(invalid())
    }
}
impl Plan {
    pub(crate) async fn list_workspace_recovery(&self) -> std::result::Result<Vec<Value>, String> {
        let root = self.harness.root.clone();
        self.store.run(move |db| {
            let Some((logical, attempt)) = candidate(db)? else {
                return Ok(vec![]);
            };
            if !Uuid::parse_str(&attempt).is_ok_and(|v| v.get_version_num()==4 && v.get_variant()==uuid::Variant::RFC4122 && v.to_string()==attempt) {
                return Ok(vec![]);
            }
            let mission: String = db.query_row("SELECT mission_id FROM captain_identity WHERE singleton=1", [], |r| r.get(0))?;
            let mut reason = blocker(db, &root, &logical)?;
            // Discovery is advisory. The claim checks the exact attempt again
            // under a transaction. Keep Git inspection outside read locks.
            if reason.is_none() && !registry(db, &logical).and_then(|s| inputs_current(db, &root, &logical, &s)).unwrap_or(false) {
                reason = Some("The checkout, pinned input, or workflow changed.".into());
            }
            if candidate(db)? != Some((logical, attempt.clone())) {
                return Ok(vec![]);
            }
            Ok(vec![json!({"scope": "captain", "mission_id": mission, "attempt_id": attempt, "title": "Captain",
                "state": if reason.is_some() {"blocked"} else {"resumable"}, "reason": reason})])
        }).await.map_err(|_| "Captain recovery unavailable".into())
    }
    pub(crate) async fn resume_workspace_recovery(
        &self,
        request: String,
        target: Target,
    ) -> std::result::Result<Value, String> {
        let (reply, rx) = oneshot::channel();
        self.queue
            .send(Command::Recover(request, target, reply))
            .await
            .map_err(|_| "Captain is stopping")?;
        rx.await.map_err(|_| "Captain recovery interrupted")?
    }
}
