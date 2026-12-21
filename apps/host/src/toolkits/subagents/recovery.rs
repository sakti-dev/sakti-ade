use super::{
    continuity::{Live, existing, invalid, lane, parent_stamp, uuid},
    *,
};
use crate::db::plan::RecoveryTarget;
use rusqlite::Result as Db;

const OBSERVE:&str="SELECT s.id,s.parent_scope,s.parent_id,a.current_attempt,a.selection_json,a.parent_stamp,x.state,x.witness,x.blocker
    FROM subagent_assignments a JOIN subagent_runs s ON s.id=a.child_id JOIN subagent_attempts x ON x.attempt_id=a.current_attempt
    WHERE a.cancelled=0 AND s.status IN ('failed','interrupted') AND s.result_json IS NULL AND x.state NOT IN ('completed','cancelled')";
struct Row {
    id: String,
    scope: String,
    parent: String,
    op: String,
    selection: String,
    stamp: String,
    state: String,
    witness: Option<String>,
    reason: Option<String>,
}
fn row(r: &rusqlite::Row<'_>) -> Db<Row> {
    Ok(Row {
        id: r.get(0)?,
        scope: r.get(1)?,
        parent: r.get(2)?,
        op: r.get(3)?,
        selection: r.get(4)?,
        stamp: r.get(5)?,
        state: r.get(6)?,
        witness: r.get(7)?,
        reason: r.get(8)?,
    })
}
pub(super) fn no_effects(c: &Connection, op: &str) -> Db<bool> {
    c.query_row("SELECT NOT EXISTS(SELECT 1 FROM codemode_runs WHERE scope='subagent' AND turn_id=?1)
        AND NOT EXISTS(SELECT 1 FROM conversation_tool_calls WHERE scope='subagent' AND turn_id=?1)
        AND NOT EXISTS(SELECT 1 FROM subagent_attempts x JOIN subagent_runs s ON s.id=x.child_id
            WHERE x.attempt_id=?1 AND (length(x.reply)>0 OR length(s.reply)>0 OR s.result_json IS NOT NULL))",[op],|r|r.get(0))
}
impl Row {
    fn current(&self, c: &Connection) -> Db<bool> {
        Ok(uuid(&self.id)
            && uuid(&self.op)
            && !self.stamp.is_empty()
            && parent_stamp(c, &self.scope, &self.parent, &self.selection)?.as_deref()
                == Some(self.stamp.as_str()))
    }
    fn proof(&self, root: &Path) -> Option<PiPreOffer> {
        let p: PiPreOffer = serde_json::from_str(self.witness.as_deref()?).ok()?;
        let s: AgentSelection = serde_json::from_str(&self.selection).ok()?;
        if s.configuration.agent_id != "pi" || s.configuration.model.is_none() {
            return None;
        }
        p.validate_role(root, s.configuration.model.as_deref(), "subagent")
            .ok()?;
        Some(p)
    }
    fn blocker(&self, c: &Connection, live: Option<&Live>, proof: bool) -> Db<Option<String>> {
        if self.state != "pre_offer" || !no_effects(c, &self.op)? {
            return Ok(Some(self.reason.clone().unwrap_or_else(||"The child may have received its prompt or called a tool. It cannot be replayed.".into())));
        }
        let Some(l) = live else {
            return Ok(Some(
                "The original parent call no longer owns a live delivery channel.".into(),
            ));
        };
        if l.stopped() || !l.pinned() || !l.durable(c)? {
            return Ok(Some(
                "The original assignment, checkout, or parent grant changed.".into(),
            ));
        }
        if !proof {
            return Ok(Some(
                "The pinned evidence or original Pi runtime, account, or model cannot be verified."
                    .into(),
            ));
        }
        Ok(None)
    }
}
pub(crate) async fn list_workspace_recovery(
    host: &crate::harnesses::Harnesses,
) -> Result<Vec<Value>, String> {
    let root = host.root();
    let rows = lane({
        let root = root.clone();
        move || {
            let c = db::open(root.join("host.sqlite3"), db::Policy::Observation)?;
            c.prepare(&format!("{OBSERVE} ORDER BY s.id"))?
                .query_map([], row)?
                .collect::<Db<Vec<_>>>()
        }
    })
    .await?;
    let mut out = Vec::new();
    for r in rows {
        let live = existing(&root, &r.id);
        let retained = match live {
            Some(l) if l.live().await => Some(l),
            _ => None,
        };
        if let Some(value)=lane({let root=root.clone();move||{
            // No outstanding row iterator or SQLite transaction while validating the provider.
            let valid=r.state=="pre_offer" && retained.as_ref().is_some_and(|l|l.pins_available()) && r.proof(&root).is_some();
            let c=db::open(root.join("host.sqlite3"),db::Policy::Observation)?;
            let latest=c.query_row(&format!("{OBSERVE} AND s.id=? AND a.current_attempt=?"),(&r.id,&r.op),row).optional()?;
            let Some(r)=latest else{return Ok(None)};
            if !r.current(&c)?{return Ok(None)}
            let reason=r.blocker(&c,retained.as_deref(),valid)?;
            Ok(Some(json!({"scope":"subagent","mission_id":r.id,"attempt_id":r.op,"title":"Subagent",
                "state":if reason.is_some(){"blocked"}else{"resumable"},"reason":reason})))
        }}).await?{out.push(value)}
    }
    Ok(out)
}
pub(crate) async fn resume_workspace_recovery(
    host: &crate::harnesses::Harnesses,
    request_id: String,
    target: RecoveryTarget,
) -> Result<Value, String> {
    if target.scope != "subagent"
        || !uuid(&request_id)
        || !uuid(&target.mission_id)
        || !uuid(&target.attempt_id)
    {
        return Err("Invalid child recovery identity".into());
    }
    let root = host.root();
    // An HTTP disconnect cannot abandon a successfully committed claim.
    tokio::spawn(async move {
        let live=existing(&root,&target.mission_id);
        let live=match live{Some(l) if l.live().await=>Some(l),_=>None};
        let (receipt,launch)=lane({let live=live.clone();move||{
            let c=db::open(root.join("host.sqlite3"),db::Policy::Delivery)?;
            let old=c.query_row(&format!("{OBSERVE} AND s.id=? AND a.current_attempt=?"),
                (&target.mission_id,&target.attempt_id), row).optional()?;
            let proof=old.as_ref().filter(|old|old.state=="pre_offer" && live.as_ref().is_some_and(|l|l.pins_available())).and_then(|old|old.proof(&root));
            let tx=db::begin_immediate(&c)?;
            let member:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM workspace_recovery_requests r,json_each(r.targets) t
                WHERE r.request_id=?1 AND json_extract(t.value,'$.scope')='subagent' AND json_extract(t.value,'$.mission_id')=?2
                AND json_extract(t.value,'$.attempt_id')=?3)",params![request_id,target.mission_id,target.attempt_id],|r|r.get(0))?;
            if !member{return Err(invalid())}
            let receipt=|outcome:&str,reason:Option<String>|json!({"scope":"subagent","mission_id":target.mission_id,
                "attempt_id":target.attempt_id,"outcome":outcome,"reason":reason});
            if let Some(saved)=tx.query_row("SELECT outcome,reason FROM workspace_recovery_results
                WHERE request_id=? AND mission_id=? AND attempt_id=?",params![request_id,target.mission_id,target.attempt_id],
                |r|Ok(receipt(&r.get::<_,String>(0)?,r.get(1)?))).optional()?{return Ok((saved,None))}
            let latest=tx.query_row(&format!("{OBSERVE} AND s.id=? AND a.current_attempt=?"),(&target.mission_id,&target.attempt_id),row).optional()?;
            let mut outcome="stale";let mut reason=Some("The child or its parent is no longer current.".to_string());let mut launch=None;
            if let Some(r)=latest && r.current(&tx)?{
                outcome="blocked";let matched=proof.is_some()&&old.as_ref().is_some_and(|o|o.witness==r.witness);
                reason=r.blocker(&tx,live.as_deref(),matched)?;
                if reason.is_none(){
                    let next=Uuid::new_v4().to_string();
                    if tx.execute("UPDATE subagent_assignments SET current_attempt=?1 WHERE child_id=?2 AND current_attempt=?3 AND cancelled=0",
                        (&next,&r.id,&r.op))?!=1{return Err(invalid())}
                    tx.execute("INSERT INTO subagent_attempts(attempt_id,child_id,prior,state) VALUES(?,?,?,'admitted')",(&next,&r.id,&r.op))?;
                    if tx.execute("UPDATE subagent_runs SET status='running',ended_ms=NULL WHERE id=? AND status='interrupted' AND result_json IS NULL",[&r.id])?!=1{return Err(invalid())}
                    launch=Some((next,proof.ok_or_else(invalid)?));outcome="resumed";
                }
            }
            tx.execute("INSERT INTO workspace_recovery_results(request_id,mission_id,attempt_id,outcome,reason) VALUES(?,?,?,?,?)",
                params![request_id,target.mission_id,target.attempt_id,outcome,reason])?;
            tx.commit()?;Ok((receipt(outcome,reason),launch))
        }}).await?;
        if let Some(next)=launch && let Some(l)=live {let _=l.wake.send(next).await;}
        Ok(receipt)
    }).await.map_err(|_|"Child recovery owner interrupted".to_string())?
}
