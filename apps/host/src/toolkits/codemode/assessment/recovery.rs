use super::{journal::*, *};
use crate::{db::plan::RecoveryTarget, plan::native::PiPreOffer};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::path::Path;
use uuid::Uuid;

const UNKNOWN: &str =
    "The assessment prompt or a tool may have run. Its partial answer is not a submission.";
const PARENT: &str = "The assessment's original parent, approval, evidence or selected runtime is no longer current.";
const PROFILE: &str =
    "The original Pi process, private directory, profile or pinned model cannot be verified.";
const STALE: &str = "This is not the current interrupted assessment attempt.";

fn reason(c: &Connection, a: &Attempt, owners: &Owners) -> rusqlite::Result<Option<&'static str>> {
    if a.assignment(c, owners, true)?.is_none() {
        return Ok(Some(PARENT));
    }
    if a.successor && a.state == "interrupted" {
        return Ok(Some(
            "The one explicitly authorized replacement has already run.",
        ));
    }
    if a.state != "interrupted" || a.witness.is_none() || !no_effects(c, &a.physical)? {
        return Ok(Some(UNKNOWN));
    }
    Ok(None)
}
fn verify(root: &Path, a: &Attempt) -> Option<PiPreOffer> {
    if a.selection.configuration.agent_id != "pi" || !a.path_ok(root) {
        return None;
    }
    let model = a.selection.configuration.model.as_deref()?;
    let p: PiPreOffer = serde_json::from_str(a.witness.as_deref()?).ok()?;
    p.validate_role(root, Some(model), "assessment").ok()?;
    Some(p)
}

pub(crate) async fn list_workspace_recovery(host: &Harnesses) -> Result<Vec<Value>, String> {
    let Some(owners) = host.0.assessment_owners.get().copied() else {
        return Ok(vec![]);
    };
    let root = host.root();
    let checks=sql(root.clone(),move|c|{
        let tx=c.transaction()?;
        let ids=tx.prepare("SELECT s.id FROM assessment_sessions s JOIN assessment_attempts a ON a.id=s.active AND a.session=s.id
            WHERE a.state IN ('interrupted','unknown') ORDER BY s.id")?.query_map([],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let rows=ids.iter().map(|id|{
            let a=Attempt::load(&tx,id)?.ok_or_else(invalid)?;
            let r=reason(&tx,&a,&owners)?;Ok((a,r))
        }).collect::<rusqlite::Result<Vec<_>>>()?;
        tx.commit()?;
        Ok(rows.into_iter().map(|(a,r)|{let r=r.or_else(||verify(&root,&a).is_none().then_some(PROFILE)); (a,r)}).collect::<Vec<_>>())
    }).await?;
    let mut rows = Vec::with_capacity(checks.len());
    for (a, mut r) in checks {
        if r.is_none()
            && !a
                .pins(host.root(), owners, true, host.0.stop.subscribe())
                .await
        {
            r = Some(PARENT)
        }
        rows.push(
            json!({"scope":"assessment","mission_id":a.target,"attempt_id":a.physical,
            "title":if a.kind=="merge"{"Merge repair assessment"}else{"Worker recovery assessment"},
            "state":if r.is_some(){"blocked"}else{"resumable"},"reason":r}),
        );
    }
    Ok(rows)
}

fn member(c: &Connection, key: &str, t: &RecoveryTarget) -> rusqlite::Result<()> {
    let raw: String = c.query_row(
        "SELECT targets FROM workspace_recovery_requests WHERE request_id=?",
        [key],
        |r| r.get(0),
    )?;
    let targets: Vec<RecoveryTarget> = serde_json::from_str(&raw).map_err(|_| invalid())?;
    if !uuid(key)
        || t.scope != "assessment"
        || !uuid(&t.mission_id)
        || !uuid(&t.attempt_id)
        || targets
            .iter()
            .filter(|x| x.mission_id == t.mission_id)
            .count()
            != 1
        || !targets.iter().any(|x| {
            x.scope == t.scope && x.mission_id == t.mission_id && x.attempt_id == t.attempt_id
        })
    {
        return Err(invalid());
    }
    Ok(())
}
fn result(t: &RecoveryTarget, o: &str, r: Option<&str>) -> Value {
    json!({"scope":"assessment","mission_id":t.mission_id,"attempt_id":t.attempt_id,"outcome":o,"reason":r})
}
pub(crate) async fn resume_workspace_recovery(
    host: &Harnesses,
    request_id: String,
    target: RecoveryTarget,
) -> Result<Value, String> {
    let owners = host
        .0
        .assessment_owners
        .get()
        .copied()
        .ok_or("Assessment owners unavailable")?;
    let root = host.root();
    let stop = host.0.stop.subscribe();
    let stop2 = stop.clone();
    let key = request_id.clone();
    let target0 = target.clone();
    let candidate = sql(root.clone(), move |c| {
        member(c, &key, &target0)?;
        Ok(Attempt::load(c, &target0.mission_id)?
            .filter(|r| r.physical == target0.attempt_id && r.state == "interrupted"))
    })
    .await?;
    let pins = if let Some(a) = candidate {
        a.pins(host.root(), owners, true, stop.clone()).await
    } else {
        false
    };
    let (receipt,launch)=sql(root.clone(),move|c|{
        member(c,&request_id,&target)?;
        // Verification can read private profile metadata. Do it with no SQLite transaction open.
        let checked=Attempt::load(c,&target.mission_id)?.filter(|a|a.physical==target.attempt_id && a.state=="interrupted")
            .and_then(|a|verify(&root,&a).map(|w|(a.witness,w)));
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        member(&tx,&request_id,&target)?;
        let cached=tx.query_row("SELECT attempt_id,outcome,reason FROM workspace_recovery_results WHERE request_id=? AND mission_id=?",
            params![request_id,target.mission_id],|r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?))).optional()?;
        if let Some((op,o,r))=cached{
            if op!=target.attempt_id{return Err(invalid())}
            return Ok((result(&target,&o,r.as_deref()),None))
        }
        let mut outcome="stale";let mut why=Some(STALE);let mut launch=None;
        if let Some(a)=Attempt::load(&tx,&target.mission_id)?
            && a.physical==target.attempt_id && matches!(a.state.as_str(),"interrupted"|"unknown") {
            outcome="blocked";
            why=reason(&tx,&a,&owners)?;
            if why.is_none() && !pins{why=Some(PARENT)}
            if why.is_none() && stopping(&stop2){why=Some("The Host is stopping.")}
            if why.is_none(){
                if let Some((raw,proof))=checked.filter(|(r,_)|r==&a.witness){
                    let op=Uuid::new_v4().to_string();
                    tx.execute("INSERT INTO assessment_attempts(id,session,previous,state,witness) VALUES(?,?,?,'reserved',?)",
                        params![op,a.target,a.physical,raw])?;
                    if tx.execute("UPDATE assessment_sessions SET active=? WHERE id=? AND active=?",params![op,a.target,a.physical])?!=1{return Err(invalid())}
                    let next=Attempt::load(&tx,&a.target)?.ok_or_else(invalid)?;
                    launch=Some((next,proof));outcome="resumed";
                }else{why=Some(PROFILE)}
            }
        }
        tx.execute("INSERT INTO workspace_recovery_results(request_id,mission_id,attempt_id,outcome,reason) VALUES(?,?,?,?,?)",
            params![request_id,target.mission_id,target.attempt_id,outcome,why])?;
        tx.commit()?;Ok((result(&target,outcome,why),launch))
    }).await?;
    if let Some((a, proof)) = launch {
        let host = host.clone();
        tokio::spawn(async move {
            let root = host.root();
            let op = a.physical.clone();
            let _ = run(host, owners, a, Some(proof), None, stop).await;
            // Never re-launch a committed successor, even if cwd validation failed before start.
            let _=sql(root,move|c|c.execute("UPDATE assessment_attempts SET state='unknown' WHERE id=? AND state IN ('reserved','running')",[op])).await;
        });
    }
    Ok(receipt)
}
