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
pub(super) fn valid_id(s: &str) -> bool {
    uuid::Uuid::parse_str(s).is_ok_and(|u| {
        u.get_version_num() == 4 && u.get_variant() == uuid::Variant::RFC4122 && u.to_string() == s
    })
}

fn recovery_err<E>(_: E) -> String {
    "Leader recovery unavailable".to_owned()
}

#[derive(Clone)]
struct Evidence {
    seal: Seal,
    witness: PiPreOffer,
}
async fn evidence(db: &mut SqliteConnection, id: &str) -> Db<Option<Evidence>> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT seal,witness FROM leader_session_turns WHERE turn_id=? AND witness IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    row.map(|(s, w)| {
        Ok(Evidence {
            seal: decode(&s)?,
            witness: decode(&w)?,
        })
    })
    .transpose()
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
// Reused at offer time, after SQLite accepted a successor. All durable and
// runtime proofs must still describe the old attempt (not its successor).
async fn safe(
    db: &mut SqliteConnection,
    root: &Path,
    mid: &str,
    id: &str,
    e: &Evidence,
) -> Db<Option<&'static str>> {
    let s = &e.seal;
    let same: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM specify_turns t JOIN mission_approvals a USING(mission_id)
        WHERE t.turn_id=?1 AND t.mission_id=?2 AND a.conversation_id=?3 AND t.selection=?4
        AND t.state IN ('failed','interrupted') AND t.cancel_requested=0 AND t.reply=''
        AND NOT EXISTS (SELECT 1 FROM mission_attempts m WHERE m.mission_id=a.mission_id AND m.state IN ('queued','running')))",
    )
    .bind(id)
    .bind(mid)
    .bind(&s.position.conversation_id)
    .bind(encode(&s.selection)?)
    .fetch_one(&mut *db)
    .await?;
    if !same
        || s.mission != mid
        || s.position.role != "leader"
        || !no_effects(db, id, &s.position.conversation_id).await?
    {
        return Ok(Some(AMBIGUOUS));
    }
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
    if !matches!(source.as_str(), "human") || source != s.source || bound_grant(db, id).await? {
        return Ok(Some(GRANT));
    }
    if accepted.as_ref() != Some(&s.stamp) || !s.current_sqlx(db, root).await? {
        return Ok(Some(SCOPE));
    }
    if s.selection.configuration.agent_id != "pi"
        || e.witness
            .validate_role(root, s.selection.configuration.model.as_deref(), "leader")
            .is_err()
    {
        return Ok(Some(RUNTIME));
    }
    Ok(None)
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
    if sel.configuration.agent_id != "pi" {
        return Ok(Candidate::Blocked(RUNTIME));
    }
    let Some(e) = evidence(db, id).await? else {
        return Ok(Candidate::Blocked(AMBIGUOUS));
    };
    Ok(match safe(db, root, mid, id, &e).await? {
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
    if e.seal != *proposed || !no_effects(db, &prior, &proposed.position.conversation_id).await? {
        return invalid();
    }
    Ok(Some(e.witness))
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
                Candidate::Ready(e) if !e.seal.clean_mounts(&root).await => Some(SCOPE),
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
            if e.seal.clean_mounts(&root).await {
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
                Candidate::Ready(e)
                    if checked.as_ref().is_some_and(|v| {
                        v.seal == e.seal
                            && v.witness.runtime == e.witness.runtime
                            && v.witness.profile == e.witness.profile
                            && v.witness.salt == e.witness.salt
                    }) =>
                {
                    let next = uuid::Uuid::new_v4().to_string();
                    // Do not duplicate the human's operation ID. The old turn,
                    // reply, proposals and approval rows are never modified.
                    let inserted = sqlx::query(
                        "INSERT INTO specify_turns(turn_id,request_id,mission_id,prompt,selection,revision_at_submit,state)
                        SELECT ?1,?1,mission_id,prompt,selection,revision_at_submit,'queued' FROM specify_turns
                        WHERE turn_id=?2 AND mission_id=?3 AND state IN ('interrupted','failed') AND cancel_requested=0",
                    )
                    .bind(&next)
                    .bind(id)
                    .bind(mid)
                    .execute(&mut *tx)
                    .await?;
                    if inserted.rows_affected() != 1 {
                        return invalid();
                    }
                    let payload = unified::tagged(
                        &json!({"workspace_request":request,"prior":id}).to_string(),
                        "human",
                        &e.seal.stamp,
                    );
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
