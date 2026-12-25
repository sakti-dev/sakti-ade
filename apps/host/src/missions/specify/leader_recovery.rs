//! The notice is not an execution grant. Only the exact human target can claim a
//! fresh, operation-bound physical turn; the original transcript stays intact.
use super::{
    Run,
    native::{Db, Seal, decode, encode, invalid},
    unified,
};
use crate::{
    db::{self, plan::RecoveryTarget as Target},
    missions::specify::Specify,
    plan::native::PiPreOffer,
};
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_protocol::AgentSelection;
use serde_json::{Value, json};
use std::path::Path;

const AMBIGUOUS: &str = "The Leader may have received the prompt or used a tool. Review the previous attempt before sending a new message.";
const STALE: &str = "This is no longer the current Leader attempt.";
const SCOPE: &str = "The Mission phase, checkout, permissions, or selected workflow changed.";
const RUNTIME: &str = "The original runtime, model, or provider profile cannot be verified.";
const GRANT: &str =
    "This turn belongs to a separate approval or orchestration operation; it cannot be replayed.";
const UNSETTLED: &str = "An earlier Leader operation was interrupted or is still unresolved. Its recorded result must be inspected before resuming.";
pub(super) fn valid_id(s: &str) -> bool {
    uuid::Uuid::parse_str(s).is_ok_and(|u| {
        u.get_version_num() == 4 && u.get_variant() == uuid::Variant::RFC4122 && u.to_string() == s
    })
}

fn recovery_err<E>(_: E) -> String {
    "Leader recovery unavailable".to_owned()
}

// The observation read and the claiming write must describe the same durable
// attempt. Pi keeps its salted witness identity; Codex has none.
fn same_evidence(a: &Evidence, b: &Evidence) -> bool {
    a.seal == b.seal
        && a.mode == b.mode
        && a.dispatch == b.dispatch
        && match (&a.witness, &b.witness) {
            (None, None) => true,
            (Some(x), Some(y)) => {
                x.runtime == y.runtime && x.profile == y.profile && x.salt == y.salt
            }
            _ => false,
        }
}

// One Host-authored instruction. The prior human input is history here, never
// a fresh action, and no recorded effect is assumed safe to repeat.
fn continuation(objective: &str) -> String {
    let objective: String = objective.chars().take(1200).collect();
    format!(
        "Continue the interrupted Leader objective from the Mission's durable state.\n\n\
         The earlier request below is the historical objective, not a new action:\n{objective}\n\n\
         Inspect the current state with the tools already granted to this turn. Do not repeat \
         any earlier tool call, edit, Build or approval merely because its reply was \
         interrupted. Reconcile every recorded or uncertain effect first, then continue the \
         work and report what you verified."
    )
}

/// How one durable, terminal Leader attempt may be continued. A Pi attempt
/// needs its adapter's positive pre-offer witness; a Codex attempt is
/// classified from the Host's own durable dispatch record instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Recovery {
    /// Positively proven unoffered and effect-free. The human's original input
    /// may be offered exactly once in a fresh session.
    Unoffered,
    /// The prompt may have reached the model. It is never replayed; the Host
    /// authors one continuation instruction instead.
    Offered,
}

#[derive(Clone)]
struct Evidence {
    seal: Seal,
    mode: Recovery,
    witness: Option<PiPreOffer>,
    dispatch: Option<String>,
}

// One durable verdict per attempt: the adapter witness for Pi, the Host's own
// dispatch record for Codex. Nothing here reads transcript text.
async fn evidence(db: &mut SqliteConnection, id: &str) -> Db<Option<Evidence>> {
    let row: Option<(String, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT n.seal,t.selection,n.witness,t.dispatch_evidence
         FROM leader_session_turns n JOIN specify_turns t USING(turn_id) WHERE t.turn_id=?",
    )
    .bind(id)
    .fetch_optional(&mut *db)
    .await?;
    let Some((seal, selection, witness, dispatch)) = row else {
        return Ok(None);
    };
    let seal: Seal = decode(&seal)?;
    let selection: AgentSelection = decode(&selection)?;
    let witness: Option<PiPreOffer> = witness.map(|w| decode(&w)).transpose()?;
    let mode = match (
        selection.configuration.agent_id.as_str(),
        dispatch.as_deref(),
    ) {
        // Pi keeps its adapter's positive pre-offer proof.
        ("pi", _) if witness.is_some() => Recovery::Unoffered,
        // For Codex a recorded non-dispatch is the only proof that may replay.
        ("codex", Some("not_dispatched")) => Recovery::Unoffered,
        // A dispatched prompt, or a crash that left no dispatch record, may
        // have reached the model.
        ("codex", Some("dispatched") | None) if witness.is_none() => Recovery::Offered,
        _ => return Ok(None),
    };
    Ok(Some(Evidence {
        seal,
        mode,
        witness,
        dispatch,
    }))
}

async fn no_effects(db: &mut SqliteConnection, id: &str, conversation: &str) -> Db<bool> {
    sqlx::query_scalar(
        "SELECT NOT EXISTS (SELECT 1 FROM codemode_runs WHERE scope='specify' AND turn_id=?1)
       AND NOT EXISTS (SELECT 1 FROM codemode_pending_approvals WHERE scope='specify' AND (turn_id=?1 OR (conversation_id=?2 AND status='pending')))
       AND NOT EXISTS (SELECT 1 FROM specify_revisions WHERE source_turn_id=?1)
       AND NOT EXISTS (SELECT 1 FROM toolkit_build_requests WHERE turn_id=?1)
       AND NOT EXISTS (SELECT 1 FROM leader_adjustments WHERE turn_id=?1)",
    )
    .bind(id)
    .bind(conversation)
    .fetch_one(db)
    .await
}
async fn bound_grant(db: &mut SqliteConnection, id: &str) -> Db<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM leader_build_recovery WHERE turn_id=?1)
       OR EXISTS (SELECT 1 FROM leader_adjustment_messages WHERE turn_id=?1)",
    )
    .bind(id)
    .fetch_one(db)
    .await
}
// One terminal attempt identity plus the single-active-turn fence.
async fn same_attempt(
    db: &mut SqliteConnection,
    mid: &str,
    id: &str,
    s: &Seal,
    empty_reply: bool,
) -> Db<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM specify_turns t JOIN mission_approvals a USING(mission_id)
        WHERE t.turn_id=?1 AND t.mission_id=?2 AND a.conversation_id=?3 AND t.selection=?4
        AND t.state IN ('failed','interrupted') AND t.cancel_requested=0 AND (?5=0 OR t.reply='')
        AND NOT EXISTS (SELECT 1 FROM mission_attempts m WHERE m.mission_id=a.mission_id AND m.state IN ('queued','running')))",
    )
    .bind(id)
    .bind(mid)
    .bind(&s.position.conversation_id)
    .bind(encode(&s.selection)?)
    .bind(if empty_reply { 1_i64 } else { 0_i64 })
    .fetch_one(&mut *db)
    .await
}

// The authority, prompt and grant proofs shared by both recovery modes. All
// durable and runtime proofs must still describe the old attempt.
async fn spine(
    db: &mut SqliteConnection,
    root: &Path,
    mid: &str,
    id: &str,
    s: &Seal,
    e: &Evidence,
) -> Db<Option<&'static str>> {
    let frozen: String =
        sqlx::query_scalar("SELECT prompt FROM specify_turns WHERE turn_id=? AND mission_id=?")
            .bind(id)
            .bind(mid)
            .fetch_one(&mut *db)
            .await?;
    if super::native::hash(frozen) != s.prompt {
        return Ok(Some(AMBIGUOUS));
    }
    let (source, accepted) = unified::accepted_sqlx(db, id).await?;
    // A recovery successor that never reached its provider may itself be
    // reclaimed. It never borrowed a human grant for anything that ran.
    let grant_ok = source == s.source
        && match source.as_str() {
            "human" => true,
            "recovery" => e.dispatch.as_deref() == Some("not_dispatched"),
            _ => false,
        };
    if !grant_ok || bound_grant(db, id).await? {
        return Ok(Some(GRANT));
    }
    if accepted.as_ref() != Some(&s.stamp) || !s.current_sqlx(db, root).await? {
        return Ok(Some(SCOPE));
    }
    Ok(None)
}

// Reused at offer time, after SQLite accepted a successor. The prompt was
// positively proven unoffered and effect-free, so it may be offered once.
async fn safe(
    db: &mut SqliteConnection,
    root: &Path,
    mid: &str,
    id: &str,
    e: &Evidence,
) -> Db<Option<&'static str>> {
    let s = &e.seal;
    // Pi keeps the stricter empty-reply requirement. A Codex non-dispatch may
    // legitimately carry a Host error message rather than model output.
    let empty_reply = s.selection.configuration.agent_id == "pi";
    if !same_attempt(db, mid, id, s, empty_reply).await?
        || s.mission != mid
        || s.position.role != "leader"
        || !no_effects(db, id, &s.position.conversation_id).await?
    {
        return Ok(Some(AMBIGUOUS));
    }
    if let Some(reason) = spine(db, root, mid, id, s, e).await? {
        return Ok(Some(reason));
    }
    if s.selection.configuration.agent_id == "pi" {
        let Some(witness) = e.witness.as_ref() else {
            return Ok(Some(RUNTIME));
        };
        if witness
            .validate_role(root, s.selection.configuration.model.as_deref(), "leader")
            .is_err()
        {
            return Ok(Some(RUNTIME));
        }
    }
    Ok(None)
}

// A live script or an unresolved approval decision is not a settled fact.
// Historical approved, denied or interrupted cards are decided history.
async fn in_flight(db: &mut SqliteConnection, id: &str, conversation: &str) -> Db<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM codemode_runs
         WHERE scope='specify' AND turn_id=?1 AND status='running')
         OR EXISTS(SELECT 1 FROM codemode_pending_approvals
         WHERE scope='specify' AND status='pending' AND (turn_id=?1 OR conversation_id=?2))",
    )
    .bind(id)
    .bind(conversation)
    .fetch_one(db)
    .await
}

// Codex only. Historical interrupted, timed-out or aborted receipts are
// settled facts to carry forward; only a live script or an unresolved decision
// keeps the successor from being admitted.
async fn continuable(
    db: &mut SqliteConnection,
    root: &Path,
    mid: &str,
    id: &str,
    e: &Evidence,
) -> Db<Option<&'static str>> {
    let s = &e.seal;
    if e.mode != Recovery::Offered
        || e.witness.is_some()
        || s.selection.configuration.agent_id != "codex"
        || !same_attempt(db, mid, id, s, false).await?
        || s.mission != mid
        || s.position.role != "leader"
    {
        return Ok(Some(AMBIGUOUS));
    }
    if in_flight(db, id, &s.position.conversation_id).await? {
        return Ok(Some(UNSETTLED));
    }
    spine(db, root, mid, id, s, e).await
}

enum Candidate {
    Stale,
    Blocked(&'static str),
    Ready(Box<Evidence>),
}
async fn candidate(db: &mut SqliteConnection, root: &Path, mid: &str, id: &str) -> Db<Candidate> {
    let row: Option<(String, String, String, bool)> = sqlx::query_as(
        "SELECT turn_id,state,selection,cancel_requested FROM specify_turns WHERE mission_id=? ORDER BY seq DESC LIMIT 1",
    )
    .bind(mid)
    .fetch_optional(&mut *db)
    .await?;
    let Some((last, state, sel, cancel)) = row else {
        return Ok(Candidate::Stale);
    };
    if last != id || cancel || !matches!(state.as_str(), "interrupted" | "failed") {
        return Ok(Candidate::Stale);
    }
    let sel: AgentSelection = decode(&sel)?;
    if !matches!(sel.configuration.agent_id.as_str(), "pi" | "codex") {
        return Ok(Candidate::Blocked(RUNTIME));
    }
    let Some(e) = evidence(db, id).await? else {
        return Ok(Candidate::Blocked(AMBIGUOUS));
    };
    let reason = match e.mode {
        Recovery::Unoffered => safe(db, root, mid, id, &e).await?,
        Recovery::Offered => continuable(db, root, mid, id, &e).await?,
    };
    Ok(match reason {
        Some(reason) => Candidate::Blocked(reason),
        None => Candidate::Ready(Box::new(e)),
    })
}

pub(super) async fn prior_proof(
    db: &mut SqliteConnection,
    successor: &str,
    proposed: &Seal,
) -> Db<Option<PiPreOffer>> {
    let prior: Option<String> =
        sqlx::query_scalar("SELECT prior FROM leader_recovery_successors WHERE successor=?")
            .bind(successor)
            .fetch_optional(&mut *db)
            .await?;
    let Some(prior) = prior else { return Ok(None) };
    let Some(e) = evidence(db, &prior).await? else {
        return invalid();
    };
    // Codex recovery never reuses a Pi-shaped pre-offer identity and is
    // revalidated by `codex_still_dispatchable` at its offer boundary. A forced
    // fresh session also cannot reproduce the old checkpoint seal.
    if e.seal.selection.configuration.agent_id == "codex" {
        return Ok(None);
    }
    if e.seal != *proposed || !no_effects(db, &prior, &proposed.position.conversation_id).await? {
        return invalid();
    }
    Ok(e.witness)
}

pub(super) async fn still_dispatchable(db: &mut SqliteConnection, run: &Run, s: &Seal) -> Db<bool> {
    let id = &run.turn.turn.turn_id;
    let old: String =
        sqlx::query_scalar("SELECT prior FROM leader_recovery_successors WHERE successor=?")
            .bind(id)
            .fetch_one(&mut *db)
            .await?;
    let Some(e) = evidence(db, &old).await? else {
        return Ok(false);
    };
    Ok(e.seal == *s
        && safe(db, &run.root, &run.turn.mission.mission_id, &old, &e)
            .await?
            .is_none()
        && no_effects(db, id, &s.position.conversation_id).await?
        && run.current_sqlx(db).await?)
}

/// The Codex successor offer boundary. A forced fresh session cannot match the
/// old checkpoint seal, so this revalidates the old attempt's durable proof and
/// the successor's own identity instead of comparing seals.
pub(super) async fn codex_still_dispatchable(
    db: &mut SqliteConnection,
    run: &Run,
    s: &Seal,
) -> Db<bool> {
    let id = &run.turn.turn.turn_id;
    let mid = &run.turn.mission.mission_id;
    if s.mission != *mid
        || s.position.role != "leader"
        || s.checkpoint.is_some()
        || s.selection.configuration.agent_id != "codex"
        || s.selection != run.turn.turn.selection
    {
        return Ok(false);
    }
    let Some(old) = sqlx::query_scalar::<_, String>(
        "SELECT prior FROM leader_recovery_successors WHERE successor=?",
    )
    .bind(id)
    .fetch_optional(&mut *db)
    .await?
    else {
        return Ok(false);
    };
    let Some(e) = evidence(db, &old).await? else {
        return Ok(false);
    };
    let reason = match e.mode {
        Recovery::Unoffered => safe(db, &run.root, mid, &old, &e).await?,
        Recovery::Offered => continuable(db, &run.root, mid, &old, &e).await?,
    };
    if reason.is_some() {
        return Ok(false);
    }
    // The successor is the one claimed turn, its prompt is the text it was
    // admitted with, and it has not acted yet.
    let Some(stored) = sqlx::query_scalar::<_, String>(
        "SELECT prompt FROM specify_turns WHERE turn_id=?1 AND mission_id=?2 AND state IN ('queued','running')",
    )
    .bind(id)
    .bind(mid)
    .fetch_optional(&mut *db)
    .await?
    else {
        return Ok(false);
    };
    if super::native::hash(&stored) != s.prompt {
        return Ok(false);
    }
    let (source, _) = unified::accepted_sqlx(db, id).await?;
    Ok(source == "recovery"
        && no_effects(db, id, &s.position.conversation_id).await?
        && run.current_sqlx(db).await?)
}

async fn receipt(db: &mut SqliteConnection, request: &str, t: &Target) -> Db<Option<Value>> {
    // This role never serves or claims another scope's globally keyed receipt.
    if t.scope != "leader"
        || !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM workspace_recovery_requests q,json_each(q.targets) j
        WHERE q.request_id=?1 AND json_extract(j.value,'$.scope')='leader'
        AND json_extract(j.value,'$.mission_id')=?2 AND json_extract(j.value,'$.attempt_id')=?3)",
        )
        .bind(request)
        .bind(&t.mission_id)
        .bind(&t.attempt_id)
        .fetch_one(&mut *db)
        .await?
    {
        return invalid();
    }
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT outcome,reason FROM workspace_recovery_results WHERE request_id=?1 AND mission_id=?2 AND attempt_id=?3",
    )
    .bind(request)
    .bind(&t.mission_id)
    .bind(&t.attempt_id)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(outcome, reason)| {
        json!({"scope":"leader","mission_id":t.mission_id,
            "attempt_id":t.attempt_id,"outcome":outcome,"reason":reason})
    }))
}

impl Specify {
    async fn original_leader_available(&self, selection: &AgentSelection) -> Result<bool, String> {
        match self.recovery_selection(selection.clone()).await {
            Ok(value) => Ok(&value == selection),
            Err(e)
                if matches!(
                    e.as_str(),
                    "unknown_agent"
                        | "agent_unavailable"
                        | "unsupported_configuration"
                        | "profile_mismatch"
                        | "policy_unsupported"
                        | "harness_auth_required"
                ) =>
            {
                Ok(false)
            }
            Err(e) => Err(e), // A failing inventory hook is not a durable denial.
        }
    }
    pub(crate) async fn list_workspace_recovery(&self) -> Result<Vec<Value>, String> {
        let root = self.recovery_root().to_owned();
        let file = root.join("host.sqlite3");
        let rows = async {
            let mut conn = db::connect_sqlite(&file, db::Policy::Observation).await?;
            let mut tx = conn.begin().await?;
            let ids: Vec<(String, String)> = sqlx::query_as(
                "SELECT t.mission_id,t.turn_id FROM specify_turns t
               WHERE t.seq=(SELECT max(k.seq) FROM specify_turns k WHERE k.mission_id=t.mission_id)
               AND t.cancel_requested=0 AND t.state IN ('interrupted','failed')
               ORDER BY t.mission_id",
            )
            .fetch_all(&mut *tx)
            .await?;
            let mut found = vec![];
            for (mid, id) in ids {
                if valid_id(&mid) && valid_id(&id) {
                    let state = candidate(&mut tx, &root, &mid, &id).await?;
                    found.push((mid, id, state));
                }
            }
            tx.commit().await?;
            Ok::<_, sqlx::Error>(found)
        }
        .await
        .map_err(recovery_err)?;
        let mut items = vec![];
        for (mid, id, state) in rows {
            let reason = match state {
                Candidate::Stale => continue,
                Candidate::Blocked(r) => Some(r),
                // Exact replay needs an unchanged checkout. A continuation expects
                // partial edits and proves identity through its current seal.
                Candidate::Ready(e)
                    if e.mode == Recovery::Unoffered && !e.seal.clean_mounts(&root).await =>
                {
                    Some(SCOPE)
                }
                Candidate::Ready(e)
                    if !self.original_leader_available(&e.seal.selection).await? =>
                {
                    Some(RUNTIME)
                }
                Candidate::Ready(_) => None,
            };
            items.push(
                json!({"scope":"leader","mission_id":mid,"attempt_id":id,"title":"Mission Leader",
                "state":if reason.is_some(){"blocked"}else{"resumable"},"reason":reason}),
            );
        }
        Ok(items)
    }

    pub(crate) async fn resume_workspace_recovery(
        &self,
        request: String,
        target: Target,
    ) -> Result<Value, String> {
        if target.scope != "leader"
            || [&request, &target.mission_id, &target.attempt_id]
                .iter()
                .any(|v| !valid_id(v))
        {
            return Err("Invalid Leader recovery target".into());
        }
        let root = self.recovery_root().to_owned();
        let file = root.join("host.sqlite3");
        let (old, state) = async {
            let mut conn = db::connect_sqlite(&file, db::Policy::Observation).await?;
            let mut tx = conn.begin().await?;
            let old = receipt(&mut tx, &request, &target).await?;
            let state = if old.is_none() {
                candidate(&mut tx, &root, &target.mission_id, &target.attempt_id).await?
            } else {
                Candidate::Stale
            };
            tx.commit().await?;
            Ok::<_, sqlx::Error>((old, state))
        }
        .await
        .map_err(recovery_err)?;
        if let Some(row) = old {
            return Ok(row);
        }
        let mut external_reason = SCOPE;
        let checked = if let Candidate::Ready(e) = state {
            if e.mode == Recovery::Offered || e.seal.clean_mounts(&root).await {
                external_reason = RUNTIME;
                self.original_leader_available(&e.seal.selection)
                    .await?
                    .then_some(e)
            } else {
                None
            }
        } else {
            None
        };
        let root2 = root.clone();
        let (row, notify) = db::write_sqlite(&file, db::Policy::Delivery, async move |tx| {
            if let Some(r) = receipt(tx, &request, &target).await? {
                return Ok((r, false));
            }
            let mid = &target.mission_id;
            let id = &target.attempt_id;
            let decision = match candidate(tx, &root2, mid, id).await? {
                Candidate::Stale => ("stale", Some(STALE)),
                Candidate::Blocked(reason) => ("blocked", Some(reason)),
                Candidate::Ready(e) if checked.as_ref().is_some_and(|v| same_evidence(v, &e)) => {
                    let next = uuid::Uuid::new_v4().to_string();
                    // Do not duplicate the human's operation ID. The old turn,
                    // reply, proposals and approval rows are never modified.
                    let inserted = match e.mode {
                        // Offer the human's original input exactly once.
                        Recovery::Unoffered => sqlx::query(
                            "INSERT INTO specify_turns(turn_id,request_id,mission_id,prompt,selection,revision_at_submit,state)
                            SELECT ?1,?1,mission_id,prompt,selection,revision_at_submit,'queued' FROM specify_turns
                            WHERE turn_id=?2 AND mission_id=?3 AND state IN ('interrupted','failed') AND cancel_requested=0",
                        )
                        .bind(&next)
                        .bind(id)
                        .bind(mid)
                        .execute(&mut *tx)
                        .await?,
                        // Never replay a possibly offered prompt. The successor
                        // gets one Host-authored instruction instead.
                        Recovery::Offered => {
                            let objective: String = sqlx::query_scalar(
                                "SELECT prompt FROM specify_turns WHERE turn_id=? AND mission_id=?",
                            )
                            .bind(id)
                            .bind(mid)
                            .fetch_one(&mut *tx)
                            .await?;
                            sqlx::query(
                                "INSERT INTO specify_turns(turn_id,request_id,mission_id,prompt,selection,revision_at_submit,state)
                                SELECT ?,?,mission_id,?,selection,revision_at_submit,'queued' FROM specify_turns
                                WHERE turn_id=? AND mission_id=? AND state IN ('interrupted','failed') AND cancel_requested=0",
                            )
                            .bind(&next)
                            .bind(&next)
                            .bind(continuation(&objective))
                            .bind(id)
                            .bind(mid)
                            .execute(&mut *tx)
                            .await?
                        }
                    };
                    if inserted.rows_affected() != 1 {
                        return invalid();
                    }
                    // A Codex successor never borrows a human grant; only a
                    // replayed Pi input keeps the human source.
                    let source = if e.seal.selection.configuration.agent_id == "codex" {
                        "recovery"
                    } else {
                        "human"
                    };
                    let mut payload = json!({"workspace_request":request,"prior":id});
                    if e.mode == Recovery::Offered {
                        payload["continuation"] = json!(true);
                    }
                    let payload = unified::tagged(&payload.to_string(), source, &e.seal.stamp);
                    sqlx::query(
                        "INSERT INTO specify_operations(request_id,mission_id,kind,payload,result_key) VALUES (?1,?2,'turn',?3,?1)",
                    )
                    .bind(&next)
                    .bind(mid)
                    .bind(payload)
                    .execute(&mut *tx)
                    .await?;
                    sqlx::query(
                        "INSERT INTO leader_recovery_successors(prior,successor) VALUES (?,?)",
                    )
                    .bind(id)
                    .bind(&next)
                    .execute(&mut *tx)
                    .await?;
                    tracing::info!(
                        event = "leader_recovery_claim",
                        stage = "claimed",
                        mission_id = %mid,
                        attempt_id = %id,
                        successor_id = %next,
                        mode = match e.mode {
                            Recovery::Unoffered => "unoffered",
                            Recovery::Offered => "offered",
                        },
                    );
                    ("resumed", None)
                }
                Candidate::Ready(_) => ("blocked", Some(external_reason)),
            };
            sqlx::query(
                "INSERT INTO workspace_recovery_results(request_id,mission_id,attempt_id,outcome,reason) VALUES (?,?,?,?,?)",
            )
            .bind(&request)
            .bind(mid)
            .bind(id)
            .bind(decision.0)
            .bind(decision.1)
            .execute(&mut *tx)
            .await?;
            let r = receipt(tx, &request, &target)
                .await?
                .ok_or_else(|| sqlx::Error::Protocol("Missing recovery receipt".into()))?;
            Ok((r, decision.0 == "resumed"))
        })
        .await
        .map_err(recovery_err)?;
        if notify {
            self.notify_recovery();
        }
        Ok(row)
    }
}
