//! Keep origin and accepted phase next to the exact replay envelope, without changing
//! the v6 schema or treating historical rows as new mutation grants.
use super::{STORE, Specify, store};
use rusqlite::{Connection, OptionalExtension, params};
use sakti_protocol::{AgentSelection, Mission, MissionTurn, MissionTurnStatus};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::watch;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LeaderPhase {
    Specify,
    Build,
    ConflictRecovery,
    Done,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stamp {
    pub phase: LeaderPhase,
    pub revision: u32,
    pub build: Option<String>,
    pub version: u64,
    pub review: Option<String>,
    pub active: bool,
    pub merge_fenced: bool,
    pub preparation: String,
    pub delivery_phase: String,
}
pub(crate) fn stamp(c: &Connection, mid: &str) -> rusqlite::Result<Stamp> {
    let (n, b) = c
        .query_row(
            "SELECT spec_revision,build_id FROM mission_delivery_gate WHERE mission_id=?",
            [mid],
            |r| Ok((r.get::<_, u32>(0)?, r.get::<_, Option<String>>(1)?)),
        )
        .optional()?
        .unwrap_or((0, None));
    let Some(build) = b else {
        return Ok(Stamp {
            phase: LeaderPhase::Specify,
            revision: n,
            build: None,
            version: 0,
            review: None,
            active: true,
            merge_fenced: false,
            preparation: String::new(),
            delivery_phase: "specify".into(),
        });
    };
    let (raw,version,review,parked,blocker,prep):(String,u64,Option<String>,bool,Option<String>,String)=c.query_row(
        "SELECT coalesce(s.phase,'build'),coalesce(s.version,1),s.review_id,coalesce(s.resume_required,0),s.blocker,b.state
         FROM build_authorizations b JOIN mission_delivery_gate g USING(build_id,mission_id)
         JOIN specify_approvals a ON a.mission_id=b.mission_id AND a.revision=b.revision
         LEFT JOIN lifecycle_state s USING(build_id)
         WHERE b.build_id=? AND b.mission_id=? AND b.revision=g.approved_revision AND b.revision=g.spec_revision",
        params![build,mid],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))?;
    let conflict=raw=="build" && c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='wi_operations')",[],|r|r.get::<_,bool>(0))? && c.query_row("SELECT EXISTS(SELECT 1 FROM wi_operations o JOIN lifecycle_current_workers w USING(build_id,attempt_id,slice_id,project_id) WHERE o.build_id=? AND o.state='conflict' AND NOT EXISTS(SELECT 1 FROM wi_operations n WHERE n.attempt_id=o.attempt_id AND n.seq>o.seq))",[&build],|r|r.get::<_,bool>(0))?;
    // Merge owns different routes. Never grant concurrent writes on partial, in-flight,
    // or ambiguous protected-branch publication, irrespective of a cached Build phase.
    let merged: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_merged_projects WHERE build_id=?)",
        [&build],
        |r| r.get(0),
    )?;
    let merge_schema: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='mission_merge_operations')",
        [],
        |r| r.get(0),
    )?;
    let merge_fenced=merged || blocker.as_deref().is_some_and(|b|b.starts_with("merge_")) || (merge_schema && c.query_row(
        "SELECT EXISTS(SELECT 1 FROM mission_merge_operations WHERE build_id=?1 AND state IN ('queued','running','recovering'))
         OR EXISTS(SELECT 1 FROM mission_merge_steps JOIN mission_merge_operations USING(operation_id)
                   WHERE build_id=?1 AND mission_merge_steps.state IN ('merging','repairing','uncertain'))",[&build],|r|r.get::<_,bool>(0))?);
    let phase = match raw.as_str() {
        "build" if conflict => LeaderPhase::ConflictRecovery,
        "build" => LeaderPhase::Build,
        "verify" | "in_review" | "done" => LeaderPhase::Done,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(Stamp {
        phase,
        revision: n,
        build: Some(build),
        version,
        merge_fenced,
        active: raw == "build"
            && !merge_fenced
            && !parked
            && review.is_none()
            && blocker.is_none()
            && prep == "ready",
        review,
        preparation: prep,
        delivery_phase: raw,
    })
}
pub(super) fn tagged(payload: &str, source: &str, stamp: &Stamp) -> String {
    json!({"leader_request":payload,"source":source,"accepted":stamp}).to_string()
}
pub(crate) fn accepted(c: &Connection, id: &str) -> rusqlite::Result<(String, Option<Stamp>)> {
    let raw:String=c.query_row("SELECT o.payload FROM specify_turns t JOIN specify_operations o USING(mission_id,request_id) WHERE t.turn_id=? AND o.kind='turn' AND o.result_key=t.turn_id",[id],|r|r.get(0))?;
    let v: Value = serde_json::from_str(&raw).map_err(|_| rusqlite::Error::InvalidQuery)?;
    Ok((
        v["source"].as_str().unwrap_or("legacy").into(),
        v.get("accepted")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
    ))
}
impl Specify {
    /// Host-only trigger. Never borrow a human recovery/adjustment grant or replay a claimed turn.
    pub(crate) async fn run_unified_leader_turn(
        &self,
        mission: Mission,
        source: &'static str,
        id: String,
        selection: AgentSelection,
        prompt: String,
        mut stop: watch::Receiver<bool>,
    ) -> Result<MissionTurn, String> {
        if prompt.is_empty() || prompt.len() > 8192 {
            return Err("invalid_request".into());
        }
        let mid = mission.mission_id.clone();
        let key = id.clone();
        let mid2 = mid.clone();
        let result=self.write(move|c|{
            let stamp=stamp(c,&mid2)?;
            let op=store::Op{id:key.clone(),mission:mid2.clone(),kind:"turn",payload:json!({"source":source,"prompt":prompt,"selection":selection}).to_string()};
            if let Some(previous)=op.replay(c)?{if previous!=key{return Err(STORE)}return Ok(())}
            if source=="kickoff"{
                if stamp.phase!=LeaderPhase::Specify || !c.query_row("SELECT EXISTS(SELECT 1 FROM mission_attempts WHERE mission_id=? AND attempt_id=? AND state='running')",params![mid2,key],|r|r.get::<_,bool>(0))?{return Err(STORE)}
            }else{store::idle(c,&mission)?}
            c.execute("INSERT INTO specify_turns(turn_id,mission_id,request_id,prompt,selection,revision_at_submit,state) VALUES(?1,?2,?1,?3,?4,?5,'queued')",params![key,mid2,prompt,serde_json::to_string(&selection)?,stamp.revision])?;
            store::Op{payload:tagged(&op.payload,source,&stamp),..op}.record(c,&key)?;
            Ok(())
        }).await;
        result.map_err(|e| e.code().to_owned())?;
        self.0.wake.notify_one();
        loop {
            let (m, k) = (mid.clone(), id.clone());
            let t = self
                .read(move |c| store::turn(c, &m, &k))
                .await
                .map_err(|e| e.code().to_owned())?;
            match t.status {
                MissionTurnStatus::Queued | MissionTurnStatus::Running => (),
                _ => return Ok(t),
            }
            tokio::select! {_=tokio::time::sleep(Duration::from_millis(40))=>(),_=async { drop(stop.wait_for(|s| *s).await); }=>{
                self.write(move|c|{c.execute("UPDATE specify_turns SET cancel_requested=1,state=CASE state WHEN 'queued' THEN 'cancelled' ELSE state END,error=CASE state WHEN 'queued' THEN 'user_cancelled' ELSE error END,dispatch_evidence=CASE state WHEN 'queued' THEN 'not_dispatched' ELSE dispatch_evidence END WHERE turn_id=? AND state IN ('queued','running')",[id])?;Ok(())}).await.map_err(|e|e.code().to_owned())?;
                return Err("host_interrupted".into());
            }}
        }
    }
}
