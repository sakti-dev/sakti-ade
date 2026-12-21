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
use rusqlite::{Connection, OptionalExtension, params};
use sakti_protocol::AgentSelection;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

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

async fn db_call<T: Send + 'static>(
    root: PathBuf,
    read_only: bool,
    f: impl FnOnce(&mut Connection) -> Db<T> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(move || {
        let mut c = db::open(
            root.join("host.sqlite3"),
            if read_only {
                db::Policy::Observation
            } else {
                db::Policy::Delivery
            },
        )?;
        f(&mut c)
    })
    .await
    .map_err(|_| "Leader recovery unavailable".to_string())?
    .map_err(|_| "Leader recovery unavailable".to_owned())
}

#[derive(Clone)]
struct Evidence {
    seal: Seal,
    witness: PiPreOffer,
}
fn evidence(c: &Connection, id: &str) -> Db<Option<Evidence>> {
    let row = c
        .query_row(
            "SELECT seal,witness FROM leader_session_turns WHERE turn_id=? AND witness IS NOT NULL",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    row.map(|(s, w)| {
        Ok(Evidence {
            seal: decode(&s)?,
            witness: decode(&w)?,
        })
    })
    .transpose()
}

fn no_effects(c: &Connection, id: &str, conversation: &str) -> Db<bool> {
    c.query_row("SELECT NOT EXISTS (SELECT 1 FROM codemode_runs WHERE scope='specify' AND turn_id=?1)
       AND NOT EXISTS (SELECT 1 FROM codemode_pending_approvals WHERE scope='specify' AND (turn_id=?1 OR (conversation_id=?2 AND status='pending')))
       AND NOT EXISTS (SELECT 1 FROM specify_revisions WHERE source_turn_id=?1)
       AND NOT EXISTS (SELECT 1 FROM toolkit_build_requests WHERE turn_id=?1)
       AND NOT EXISTS (SELECT 1 FROM leader_adjustments WHERE turn_id=?1)",
       params![id,conversation],|r|r.get(0))
}
fn bound_grant(c: &Connection, id: &str) -> Db<bool> {
    c.query_row(
        "SELECT EXISTS (SELECT 1 FROM leader_build_recovery WHERE turn_id=?1)
       OR EXISTS (SELECT 1 FROM leader_adjustment_messages WHERE turn_id=?1)",
        [id],
        |r| r.get(0),
    )
}
// Reused at offer time, after SQLite accepted a successor. All durable and
// runtime proofs must still describe the old attempt (not its successor).
fn safe(
    c: &Connection,
    root: &Path,
    mid: &str,
    id: &str,
    e: &Evidence,
) -> Db<Option<&'static str>> {
    let s = &e.seal;
    let same:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM specify_turns t JOIN mission_approvals a USING(mission_id)
        WHERE t.turn_id=?1 AND t.mission_id=?2 AND a.conversation_id=?3 AND t.selection=?4
        AND t.state IN ('failed','interrupted') AND t.cancel_requested=0 AND t.reply=''
        AND NOT EXISTS (SELECT 1 FROM mission_attempts m WHERE m.mission_id=a.mission_id AND m.state IN ('queued','running')))",
        params![id,mid,s.position.conversation_id,encode(&s.selection)?],|r|r.get(0))?;
    if !same
        || s.mission != mid
        || s.position.role != "leader"
        || !no_effects(c, id, &s.position.conversation_id)?
    {
        return Ok(Some(AMBIGUOUS));
    }
    let frozen: String = c.query_row(
        "SELECT prompt FROM specify_turns WHERE turn_id=? AND mission_id=?",
        [id, mid],
        |r| r.get(0),
    )?;
    if super::native::hash(frozen) != s.prompt {
        return Ok(Some(AMBIGUOUS));
    }
    let (source, accepted) = unified::accepted(c, id)?;
    if !matches!(source.as_str(), "human") || source != s.source || bound_grant(c, id)? {
        return Ok(Some(GRANT));
    }
    if accepted.as_ref() != Some(&s.stamp) || !s.current(c, root)? {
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
fn candidate(c: &Connection, root: &Path, mid: &str, id: &str) -> Db<Candidate> {
    let row:Option<(String,String,String,bool)>=c.query_row(
        "SELECT turn_id,state,selection,cancel_requested FROM specify_turns WHERE mission_id=? ORDER BY seq DESC LIMIT 1",
        [mid],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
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
    let Some(e) = evidence(c, id)? else {
        return Ok(Candidate::Blocked(AMBIGUOUS));
    };
    Ok(match safe(c, root, mid, id, &e)? {
        Some(reason) => Candidate::Blocked(reason),
        None => Candidate::Ready(Box::new(e)),
    })
}

pub(super) fn prior_proof(
    c: &Connection,
    successor: &str,
    proposed: &Seal,
) -> Db<Option<PiPreOffer>> {
    let prior = c
        .query_row(
            "SELECT prior FROM leader_recovery_successors WHERE successor=?",
            [successor],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    let Some(prior) = prior else { return Ok(None) };
    let Some(e) = evidence(c, &prior)? else {
        return invalid();
    };
    if e.seal != *proposed || !no_effects(c, &prior, &proposed.position.conversation_id)? {
        return invalid();
    }
    Ok(Some(e.witness))
}

pub(super) fn still_dispatchable(c: &Connection, run: &Run, s: &Seal) -> Db<bool> {
    let id = &run.turn.turn.turn_id;
    let old: String = c.query_row(
        "SELECT prior FROM leader_recovery_successors WHERE successor=?",
        [id],
        |r| r.get(0),
    )?;
    let Some(e) = evidence(c, &old)? else {
        return Ok(false);
    };
    Ok(e.seal == *s
        && safe(c, &run.root, &run.turn.mission.mission_id, &old, &e)?.is_none()
        && no_effects(c, id, &s.position.conversation_id)?
        && run.current(c)?)
}

fn receipt(c: &Connection, request: &str, t: &Target) -> Db<Option<Value>> {
    // This role never serves or claims another scope's globally keyed receipt.
    if t.scope != "leader"
        || !c.query_row(
            "SELECT EXISTS(SELECT 1 FROM workspace_recovery_requests q,json_each(q.targets) j
        WHERE q.request_id=?1 AND json_extract(j.value,'$.scope')='leader'
        AND json_extract(j.value,'$.mission_id')=?2 AND json_extract(j.value,'$.attempt_id')=?3)",
            params![request, t.mission_id, t.attempt_id],
            |r| r.get::<_, bool>(0),
        )?
    {
        return invalid();
    }
    c.query_row("SELECT outcome,reason FROM workspace_recovery_results WHERE request_id=?1 AND mission_id=?2 AND attempt_id=?3",
        params![request,t.mission_id,t.attempt_id],|r|Ok(json!({"scope":"leader","mission_id":t.mission_id,
            "attempt_id":t.attempt_id,"outcome":r.get::<_,String>(0)?,"reason":r.get::<_,Option<String>>(1)?}))).optional()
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
        let for_query = root.clone();
        let rows = db_call(root.clone(), true, move |c| {
            let tx = c.transaction()?;
            let mut st = tx.prepare(
                "SELECT t.mission_id,t.turn_id FROM specify_turns t
               WHERE t.seq=(SELECT max(k.seq) FROM specify_turns k WHERE k.mission_id=t.mission_id)
               AND t.cancel_requested=0 AND t.state IN ('interrupted','failed')
               ORDER BY t.mission_id",
            )?;
            let ids = st
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Db<Vec<_>>>()?;
            drop(st);
            let mut found = vec![];
            for (mid, id) in ids {
                if valid_id(&mid) && valid_id(&id) {
                    let state = candidate(&tx, &for_query, &mid, &id)?;
                    found.push((mid, id, state));
                }
            }
            tx.commit()?;
            Ok(found)
        })
        .await?;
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
        let (r, t, p) = (request.clone(), target.clone(), root.clone());
        let (old, state) = db_call(root.clone(), true, move |c| {
            let old = receipt(c, &r, &t)?;
            let state = if old.is_none() {
                candidate(c, &p, &t.mission_id, &t.attempt_id)?
            } else {
                Candidate::Stale
            };
            Ok((old, state))
        })
        .await?;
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
        let (row,notify)=db_call(root,false,move|c|{
            let tx=c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if let Some(r)=receipt(&tx,&request,&target)? {return Ok((r,false));}
            let mid=&target.mission_id; let id=&target.attempt_id;
            let decision=match candidate(&tx,&root2,mid,id)? {
                Candidate::Stale=>("stale",Some(STALE)),
                Candidate::Blocked(reason)=>("blocked",Some(reason)),
                Candidate::Ready(e) if checked.as_ref().is_some_and(|v|v.seal==e.seal && v.witness.runtime==e.witness.runtime && v.witness.profile==e.witness.profile && v.witness.salt==e.witness.salt)=>{
                    let next=uuid::Uuid::new_v4().to_string();
                    // Do not duplicate the human's operation ID. The old turn,
                    // reply, proposals and approval rows are never modified.
                    if tx.execute("INSERT INTO specify_turns(turn_id,request_id,mission_id,prompt,selection,revision_at_submit,state)
                        SELECT ?1,?1,mission_id,prompt,selection,revision_at_submit,'queued' FROM specify_turns
                        WHERE turn_id=?2 AND mission_id=?3 AND state IN ('interrupted','failed') AND cancel_requested=0",
                        params![next,id,mid])?!=1{return invalid();}
                    let payload=unified::tagged(&json!({"workspace_request":request,"prior":id}).to_string(),"human",&e.seal.stamp);
                    tx.execute("INSERT INTO specify_operations(request_id,mission_id,kind,payload,result_key) VALUES (?1,?2,'turn',?3,?1)",params![next,mid,payload])?;
                    tx.execute("INSERT INTO leader_recovery_successors(prior,successor) VALUES (?,?)",params![id,next])?;
                    ("resumed",None)
                }
                Candidate::Ready(_)=>("blocked",Some(external_reason)),
            };
            tx.execute("INSERT INTO workspace_recovery_results(request_id,mission_id,attempt_id,outcome,reason) VALUES (?,?,?,?,?)",
                params![request,mid,id,decision.0,decision.1])?;
            let r=receipt(&tx,&request,&target)?.ok_or(rusqlite::Error::InvalidQuery)?;
            tx.commit()?;
            Ok((r,decision.0=="resumed"))
        }).await?;
        if notify {
            self.notify_recovery();
        }
        Ok(row)
    }
}
