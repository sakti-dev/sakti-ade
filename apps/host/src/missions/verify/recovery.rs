//! Exact independent-review claims. GET and candidate inspection are read only.
//! The usual Verify pump is the only executor, including after a workspace claim.
use super::{
    Action, DB, INVALID, Res, STALE, Service, chat, git, id, native,
    store::{self, Intent, Snapshot},
};
use crate::{
    db::plan::RecoveryTarget as Target,
    plan::native::{PiPreOffer, SessionPosition},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use tokio::sync::watch;

const OLD: &str = "The interrupted attempt is no longer the current independent review.";
const UNSAFE: &str =
    "The reviewer may have received the prompt or used a tool. A replay cannot be proven safe.";
const PARK: &str =
    "The Mission is parked. Use its explicit Resume control before retrying this review.";
const DRIFT: &str =
    "The approved specification, candidate, checks, instructions or reviewer changed.";
const RUNTIME: &str = "The original reviewer runtime, profile or exact model cannot be verified.";

// A positive adapter witness alone does not supersede an independently recorded effect.
pub(super) fn untouched(c: &Connection, id: &str) -> Res<bool> {
    Ok(c.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM codemode_runs WHERE scope='verify' AND turn_id=?1)
        AND NOT EXISTS(SELECT 1 FROM conversation_tool_calls WHERE scope='verify' AND turn_id=?1)
        AND NOT EXISTS(SELECT 1 FROM codemode_pending_approvals WHERE scope='verify' AND turn_id=?1)
        AND NOT EXISTS(SELECT 1 FROM verify_runs WHERE run_id=?1 AND length(partial_text)>0)",
        [id],
        |r| r.get(0),
    )?)
}

#[derive(PartialEq, Eq)]
struct Proof {
    witness: String,
    position: String,
    model: String,
}
enum Candidate {
    Stale,
    Blocked(&'static str),
    Ready(Box<(Snapshot, Proof)>),
}

fn candidate(c: &Connection, t: &Target, allow_park: bool) -> Res<Candidate> {
    let mission: Option<String> = c
        .query_row(
            "SELECT b.mission_id FROM lifecycle_reviews r
        JOIN build_authorizations b USING(build_id) WHERE r.review_id=?",
            [&t.mission_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(s) = mission.map(|m| store::load(c, &m)).transpose()?.flatten() else {
        return Ok(Candidate::Stale);
    };
    let Some(r) = s.run.as_ref() else {
        return Ok(Candidate::Stale);
    };
    if s.gate.review.as_ref() != Some(&t.mission_id)
        || r.leader
        || !s.owns(r)
        || r.id != t.attempt_id
        || !matches!(r.state.as_str(), "failed" | "interrupted")
    {
        return Ok(Candidate::Stale);
    }
    if s.gate.parked && !allow_park {
        return Ok(Candidate::Blocked(PARK));
    }
    if s.ledger.is_none() || s.seal.is_none() || r.follow_up.as_ref().is_some_and(|q| !q.authorized)
    {
        return Ok(Candidate::Blocked(DRIFT));
    }
    let Some(sel) = r.reviewer.as_ref() else {
        return Ok(Candidate::Blocked(RUNTIME));
    };
    if sel.configuration.agent_id != "pi" {
        return Ok(Candidate::Blocked(RUNTIME));
    }
    let eligible:bool=c.query_row("SELECT error_code IN ('host_interrupted','harness_timeout','harness_unavailable','invalid_response','policy_unsupported','provider_failed')
        FROM verify_runs WHERE run_id=?", [&r.id], |r|r.get(0))?;
    if !eligible {
        return Ok(Candidate::Blocked(UNSAFE));
    }
    let prompt = r
        .follow_up
        .as_ref()
        .map_or(sakti_runtime_contract::prompts::verify_kickoff(), |q| {
            q.text.as_str()
        });
    type JournalRow = (
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
    );
    let raw:Option<JournalRow>=c.query_row(
        "SELECT witness,position,seal,selection,check_json,boundary FROM verify_native_attempts
         WHERE run_id=? AND review_id=? AND prompt_revision=? AND witness IS NOT NULL AND checkpoint IS NULL",
        params![r.id,t.mission_id,native::hash(prompt.as_bytes())],|q|Ok((q.get(0)?,q.get(1)?,q.get(2)?,q.get(3)?,q.get(4)?,q.get(5)?))).optional()?;
    let Some((witness, position, seal, selection, checked, boundary)) = raw else {
        return Ok(Candidate::Blocked(UNSAFE));
    };
    if !untouched(c, &r.id)? {
        return Ok(Candidate::Blocked(UNSAFE));
    }
    let pos: SessionPosition = serde_json::from_str(&position)?;
    let current_boundary: Option<String> = c
        .query_row(
            "SELECT run_id FROM verify_runs WHERE review_id=? AND kind='review'
        AND state IN ('passed','findings') AND dispatch='dispatched' ORDER BY seq DESC LIMIT 1",
            [&t.mission_id],
            |q| q.get(0),
        )
        .optional()?;
    let current_authority = match native::authority(c, &s) {
        Ok(a) => a,
        Err(STALE) => return Ok(Candidate::Blocked(DRIFT)),
        Err(e) => return Err(e),
    };
    if pos.role != "verify"
        || pos.conversation_id != t.mission_id
        || Some(&seal) != s.seal.as_ref()
        || pos.authority_revision != current_authority
        || selection != serde_json::to_string(sel)?
        || boundary != current_boundary
        || pos.covered_exchange != boundary.as_deref().unwrap_or("")
    {
        return Ok(Candidate::Blocked(DRIFT));
    }
    let ledger = s.ledger.as_ref().ok_or(STALE)?;
    if let Some(script) = &ledger.spec.content.verification_check {
        let pins = &s.input.as_ref().ok_or(STALE)?.projects;
        let receipt = checked
            .as_deref()
            .map(serde_json::from_str::<super::check::Receipt>)
            .transpose()?;
        if !matches!((ledger.members.as_slice(),pins.as_slice(),receipt),([member],[pin],Some(r)) if r.passed_for(script,member,pin))
        {
            return Ok(Candidate::Blocked(DRIFT));
        }
    } else if checked.is_some() {
        return Ok(Candidate::Blocked(DRIFT));
    }
    let frozen_model = if let Some(m) = &sel.configuration.model {
        Some(m.clone())
    } else if let Some(last) = &boundary {
        c.query_row("SELECT json_extract(checkpoint,'$.effective_model') FROM verify_native_attempts WHERE run_id=?",
            [last],|r|r.get::<_,Option<String>>(0)).optional()?.flatten()
    } else {
        None
    };
    let Some(model) = frozen_model.filter(|m| !m.is_empty()) else {
        return Ok(Candidate::Blocked(RUNTIME));
    };
    // An interrupted continuation that covered a previous completed exchange
    // cannot switch to an unverified blank session.
    if let Some(last)=&boundary && !c.query_row(
        "SELECT EXISTS(SELECT 1 FROM verify_native_attempts WHERE run_id=? AND review_id=? AND selection=?
         AND checkpoint IS NOT NULL AND json_extract(position,'$.covered_exchange')=run_id)",
        params![last,t.mission_id,selection], |r|r.get::<_,bool>(0))? {return Ok(Candidate::Blocked(RUNTIME))}
    Ok(Candidate::Ready(Box::new((
        s,
        Proof {
            witness,
            position,
            model,
        },
    ))))
}

fn membership(c: &Connection, request: &str, t: &Target) -> Res<Option<Value>> {
    let found:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM workspace_recovery_requests r,json_each(r.targets) j
        WHERE r.request_id=?1 AND json_extract(j.value,'$.scope')='verify' AND json_extract(j.value,'$.mission_id')=?2
        AND json_extract(j.value,'$.attempt_id')=?3)",params![request,t.mission_id,t.attempt_id],|r|r.get(0))?;
    if t.scope != "verify" || !found {
        return Err(INVALID);
    }
    Ok(c.query_row("SELECT outcome,reason FROM workspace_recovery_results WHERE request_id=? AND mission_id=? AND attempt_id=?",
        params![request,t.mission_id,t.attempt_id],|r| Ok(json!({"scope":"verify","mission_id":t.mission_id,"attempt_id":t.attempt_id,
            "outcome":r.get::<_,String>(0)?,"reason":r.get::<_,Option<String>>(1)?}))).optional()?)
}

fn claim(
    c: &Connection,
    t: &Target,
    seen: &Candidate,
    allow_park: bool,
) -> Res<(&'static str, Option<&'static str>)> {
    let now = candidate(c, t, allow_park)?;
    match (&now, seen) {
        (Candidate::Stale, _) => Ok(("stale", Some(OLD))),
        (Candidate::Blocked(reason), _) | (_, Candidate::Blocked(reason)) => {
            Ok(("blocked", Some(*reason)))
        }
        (Candidate::Ready(current), Candidate::Ready(old)) if current == old => {
            let s = &current.0;
            let run = s.run.as_ref().ok_or(STALE)?;
            let next = store::enqueue(c, &t.mission_id, false, None, Some(s.reviewer()?))?;
            if let Some(q) = &run.follow_up {
                chat::bind(c, &next, &q.root, q.ordinal, &q.prior)?;
            }
            c.execute(
                "INSERT INTO verify_native_successors(prior,successor,root_run_id) VALUES(?,?,?)",
                params![run.id, next, chat::root(run)],
            )?;
            Ok(("resumed", None))
        }
        _ => Ok(("stale", Some(OLD))),
    }
}

impl Service {
    async fn external(&self, info: Candidate) -> Res<Candidate> {
        let Candidate::Ready(pair) = info else {
            return Ok(info);
        };
        if self.ports.codemode.is_none() {
            return Ok(Candidate::Blocked(RUNTIME));
        }
        let (s, proof) = &*pair;
        let (_keep, stop) = watch::channel(false);
        if !git::inspect(&self.root, s, &stop)
            .await
            .is_ok_and(|p| s.matches(&p))
        {
            return Ok(Candidate::Blocked(DRIFT));
        }
        let pos: SessionPosition = serde_json::from_str(&proof.position)?;
        let ids = s
            .input
            .as_ref()
            .ok_or(STALE)?
            .projects
            .iter()
            .map(|p| p.project_id.clone())
            .collect();
        let skills = match crate::projects::workflow_skills::load(
            &self.root,
            ids,
            crate::projects::workflow_skills::Role::Verify,
        )
        .await
        {
            Ok(skills) => skills,
            Err(reason) if reason == "Could not check required Project skills." => return Err(DB),
            Err(_) => return Ok(Candidate::Blocked(DRIFT)),
        };
        let purpose = sakti_runtime_contract::prompts::verify_candidate(
            sakti_runtime_contract::prompts::VerifyTools::CodeMode,
            s.run.as_ref().is_some_and(|r| r.follow_up.is_some()),
            &skills,
        );
        if pos.instructions_revision != native::hash(purpose.as_bytes()) {
            return Ok(Candidate::Blocked(DRIFT));
        }
        let w: PiPreOffer = serde_json::from_str(&proof.witness)?;
        let root = self.root.clone();
        let model = proof.model.clone();
        if !tokio::task::spawn_blocking(move || {
            w.validate_role(&root, Some(&model), "verify").is_ok()
        })
        .await
        .map_err(|_| DB)?
        {
            return Ok(Candidate::Blocked(RUNTIME));
        }
        Ok(Candidate::Ready(pair))
    }

    pub(crate) async fn list_workspace_recovery(&self) -> Result<Vec<Value>, String> {
        self.list_recovery().await.map_err(|e| e.0.to_owned())
    }

    async fn list_recovery(&self) -> Res<Vec<Value>> {
        let rows=self.db(false,|c|{
            let mut q=c.prepare("SELECT r.review_id,r.run_id FROM verify_runs r JOIN lifecycle_state s USING(review_id)
                WHERE s.phase='verify' AND s.blocker IS NULL AND r.kind='review' AND r.state IN ('failed','interrupted')
                AND r.error_code!='cancelled' AND r.seq=(SELECT max(v.seq) FROM verify_runs v WHERE v.review_id=r.review_id)
                ORDER BY r.review_id")?;
            let mut rows=Vec::new();
            for data in q.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?{
                let (mid,attempt)=data?;
                if !id(&mid)||!id(&attempt){continue}
                let t=Target{scope:"verify".into(),mission_id:mid,attempt_id:attempt};
                rows.push((candidate(c,&t,false)?,t));
            }
            Ok(rows)
        }).await?;
        let mut out = vec![];
        for (candidate, t) in rows {
            let reason = match self.external(candidate).await? {
                Candidate::Stale => continue,
                Candidate::Blocked(r) => Some(r),
                Candidate::Ready(_) => None,
            };
            out.push(json!({"scope":"verify","mission_id":t.mission_id,"attempt_id":t.attempt_id,
                 "title":"Independent Verify review","state":if reason.is_none(){"resumable"}else{"blocked"},"reason":reason}));
        }
        Ok(out)
    }

    pub(crate) async fn resume_workspace_recovery(
        &self,
        request: String,
        t: Target,
    ) -> Result<Value, String> {
        if t.scope != "verify" || !id(&request) || !id(&t.mission_id) || !id(&t.attempt_id) {
            return Err(INVALID.0.into());
        }
        self.resume_exact(request, t)
            .await
            .map_err(|e| e.0.to_owned())
    }

    async fn resume_exact(&self, request: String, t: Target) -> Res<Value> {
        let (r, v) = (request.clone(), t.clone());
        let step = self
            .db(false, move |c| {
                Ok(match membership(c, &r, &v)? {
                    Some(old) => Err(old),
                    None => Ok(candidate(c, &v, false)?),
                })
            })
            .await?;
        let observed = match step {
            Err(old) => return Ok(old),
            Ok(s) => self.external(s).await?,
        };
        self.db(true,move|c|{
            if let Some(old)=membership(c,&request,&t)?{return Ok(old)}
            let (out,reason)=claim(c,&t,&observed,false)?;
            c.execute("INSERT INTO workspace_recovery_results(request_id,mission_id,attempt_id,outcome,reason) VALUES(?,?,?,?,?)",
                params![request,t.mission_id,t.attempt_id,out,reason])?;
            Ok(json!({"scope":"verify","mission_id":t.mission_id,"attempt_id":t.attempt_id,"outcome":out,"reason":reason}))
        }).await
    }

    pub(super) async fn recover_command(
        &self,
        intent: Intent,
        s: Snapshot,
        unchanged: bool,
    ) -> Res<bool> {
        let t = Target {
            scope: "verify".into(),
            mission_id: s.gate.review.clone().ok_or(STALE)?,
            attempt_id: s.run.as_ref().ok_or(STALE)?.id.clone(),
        };
        let parked = matches!(&intent.action, Action::Resume);
        let probe = t.clone();
        let observed = if unchanged {
            self.external(
                self.db(false, move |c| candidate(c, &probe, parked))
                    .await?,
            )
            .await?
        } else {
            Candidate::Blocked(DRIFT)
        };
        self.db(true, move |c| {
            let Some(current) = intent.preflight(c)? else {
                return Ok(false);
            };
            if current.as_ref() != Some(&s) {
                return Err(STALE);
            }
            // Recovery never changes the lifecycle phase, discards an old
            // verdict, or clears a Mission-wide park as a side effect.
            if !unchanged || claim(c, &t, &observed, parked)?.0 != "resumed" {
                return Err(STALE);
            }
            c.execute(
                "INSERT INTO verify_requests(mission_id,request_id,payload) VALUES(?,?,?)",
                params![
                    intent.mission,
                    intent.request.request_id,
                    serde_json::to_string(&intent.action)?
                ],
            )?;
            Ok(true)
        })
        .await
    }
}
