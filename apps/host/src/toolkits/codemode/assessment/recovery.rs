use super::{journal::*, *};
use crate::{
    db::{self, plan::RecoveryTarget},
    plan::native::PiPreOffer,
};
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use std::path::Path;
use uuid::Uuid;

const UNKNOWN: &str =
    "The assessment prompt or a tool may have run. Its partial answer is not a submission.";
const PARENT: &str = "The assessment's original parent, approval, evidence or selected runtime is no longer current.";
const PROFILE: &str =
    "The original Pi process, private directory, profile or pinned model cannot be verified.";
const STALE: &str = "This is not the current interrupted assessment attempt.";

async fn reason_sqlx(
    db: &mut SqliteConnection,
    a: &Attempt,
    owners: &Owners,
) -> sqlx::Result<Option<&'static str>> {
    if a.assignment_sqlx(&mut *db, owners, true).await?.is_none() {
        return Ok(Some(PARENT));
    }
    if a.successor && a.state == "interrupted" {
        return Ok(Some(
            "The one explicitly authorized replacement has already run.",
        ));
    }
    if a.state != "interrupted" || a.witness.is_none() || !no_effects_sqlx(db, &a.physical).await? {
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
    let checks = {
        let mut db = db::connect_sqlite(&db_path(&root), db::Policy::Observation)
            .await
            .map_err(|_| "Assessment recovery unavailable".to_owned())?;
        let mut tx = db
            .begin()
            .await
            .map_err(|_| "Assessment recovery unavailable".to_owned())?;
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT s.id FROM assessment_sessions s JOIN assessment_attempts a ON a.id=s.active AND a.session=s.id
             WHERE a.state IN ('interrupted','unknown') ORDER BY s.id",
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| "Assessment recovery unavailable".to_owned())?;
        let mut loaded = Vec::with_capacity(ids.len());
        for id in ids {
            let a = Attempt::load_sqlx(&mut tx, &id)
                .await
                .map_err(|_| "Assessment recovery unavailable".to_owned())?
                .ok_or_else(|| "Assessment recovery unavailable".to_owned())?;
            let r = reason_sqlx(&mut tx, &a, &owners)
                .await
                .map_err(|_| "Assessment recovery unavailable".to_owned())?;
            loaded.push((a, r));
        }
        tx.commit()
            .await
            .map_err(|_| "Assessment recovery unavailable".to_owned())?;
        tokio::task::spawn_blocking(move || {
            loaded
                .into_iter()
                .map(|(a, r)| {
                    let r = r.or_else(|| verify(&root, &a).is_none().then_some(PROFILE));
                    (a, r)
                })
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|_| "Assessment recovery interrupted".to_owned())?
    };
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

fn check_member(raw: &str, key: &str, t: &RecoveryTarget) -> bool {
    let Ok(targets) = serde_json::from_str::<Vec<RecoveryTarget>>(raw) else {
        return false;
    };
    uuid(key)
        && t.scope == "assessment"
        && uuid(&t.mission_id)
        && uuid(&t.attempt_id)
        && targets
            .iter()
            .filter(|x| x.mission_id == t.mission_id)
            .count()
            == 1
        && targets.iter().any(|x| {
            x.scope == t.scope && x.mission_id == t.mission_id && x.attempt_id == t.attempt_id
        })
}
const MEMBER_SQL: &str = "SELECT targets FROM workspace_recovery_requests WHERE request_id=?";
async fn member_sqlx(db: &mut SqliteConnection, key: &str, t: &RecoveryTarget) -> sqlx::Result<()> {
    let raw: String = sqlx::query_scalar(MEMBER_SQL)
        .bind(key)
        .fetch_one(db)
        .await?;
    if !check_member(&raw, key, t) {
        return Err(invalid_sqlx());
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
    let candidate = {
        let mut db = db::connect_sqlite(&db_path(&root), db::Policy::Delivery)
            .await
            .map_err(|_| "Assessment store unavailable".to_owned())?;
        member_sqlx(&mut db, &request_id, &target)
            .await
            .map_err(|_| "Assessment store unavailable".to_owned())?;
        Attempt::load_sqlx(&mut db, &target.mission_id)
            .await
            .map_err(|_| "Assessment store unavailable".to_owned())?
            .filter(|r| r.physical == target.attempt_id && r.state == "interrupted")
    };
    let pins = if let Some(a) = candidate {
        a.pins(host.root(), owners, true, stop.clone()).await
    } else {
        false
    };
    let (receipt, launch) = {
        let mut db = db::connect_sqlite(&db_path(&root), db::Policy::Observation)
            .await
            .map_err(|_| "Assessment recovery unavailable".to_owned())?;
        member_sqlx(&mut db, &request_id, &target)
            .await
            .map_err(|_| "Assessment recovery unavailable".to_owned())?;
        let candidate = Attempt::load_sqlx(&mut db, &target.mission_id)
            .await
            .map_err(|_| "Assessment recovery unavailable".to_owned())?
            .filter(|a| a.physical == target.attempt_id && a.state == "interrupted");
        drop(db);
        // Verification can read private profile metadata. Do it with no SQLite transaction open.
        let root_for_verify = root.clone();
        let checked = tokio::task::spawn_blocking(move || {
            candidate.and_then(|a| verify(&root_for_verify, &a).map(|w| (a.witness, w)))
        })
        .await
        .map_err(|_| "Assessment recovery interrupted".to_owned())?;
        let req_id = request_id.clone();
        let tgt = target.clone();
        db::write_sqlite(&db_path(&root), db::Policy::Delivery, async move |tx| {
            member_sqlx(&mut *tx, &req_id, &tgt).await?;
            let cached: Option<(String, String, Option<String>)> = sqlx::query_as(
                "SELECT attempt_id,outcome,reason FROM workspace_recovery_results WHERE request_id=? AND mission_id=?",
            )
            .bind(&req_id)
            .bind(&tgt.mission_id)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some((op, o, r)) = cached {
                if op != tgt.attempt_id {
                    return Err(invalid_sqlx());
                }
                return Ok((result(&tgt, &o, r.as_deref()), None));
            }
            let mut outcome = "stale";
            let mut why = Some(STALE);
            let mut launch = None;
            if let Some(a) = Attempt::load_sqlx(&mut *tx, &tgt.mission_id).await?
                && a.physical == tgt.attempt_id
                && matches!(a.state.as_str(), "interrupted" | "unknown")
            {
                outcome = "blocked";
                why = reason_sqlx(&mut *tx, &a, &owners).await?;
                if why.is_none() && !pins {
                    why = Some(PARENT);
                }
                if why.is_none() && stopping(&stop2) {
                    why = Some("The Host is stopping.");
                }
                if why.is_none() {
                    if let Some((raw, proof)) = checked.filter(|(r, _)| r == &a.witness) {
                        let op = Uuid::new_v4().to_string();
                        sqlx::query(
                            "INSERT INTO assessment_attempts(id,session,previous,state,witness) VALUES(?,?,?,'reserved',?)",
                        )
                        .bind(&op)
                        .bind(&a.target)
                        .bind(&a.physical)
                        .bind(&raw)
                        .execute(&mut *tx)
                        .await?;
                        if sqlx::query(
                            "UPDATE assessment_sessions SET active=? WHERE id=? AND active=?",
                        )
                        .bind(&op)
                        .bind(&a.target)
                        .bind(&a.physical)
                        .execute(&mut *tx)
                        .await?
                        .rows_affected()
                            != 1
                        {
                            return Err(invalid_sqlx());
                        }
                        let next = Attempt::load_sqlx(&mut *tx, &a.target)
                            .await?
                            .ok_or_else(invalid_sqlx)?;
                        launch = Some((next, proof));
                        outcome = "resumed";
                    } else {
                        why = Some(PROFILE);
                    }
                }
            }
            sqlx::query(
                "INSERT INTO workspace_recovery_results(request_id,mission_id,attempt_id,outcome,reason) VALUES(?,?,?,?,?)",
            )
            .bind(&req_id)
            .bind(&tgt.mission_id)
            .bind(&tgt.attempt_id)
            .bind(outcome)
            .bind(why)
            .execute(&mut *tx)
            .await?;
            Ok((result(&tgt, outcome, why), launch))
        })
        .await
        .map_err(|_| "Assessment recovery unavailable".to_owned())?
    };
    if let Some((a, proof)) = launch {
        let host = host.clone();
        tokio::spawn(async move {
            let root = host.root();
            let op = a.physical.clone();
            let _ = run(host, owners, a, Some(proof), None, stop).await;
            // Never re-launch a committed successor, even if cwd validation failed before start.
            let _ = db::write_sqlite(&db_path(&root), db::Policy::Delivery, async move |tx| {
                sqlx::query(
                    "UPDATE assessment_attempts SET state='unknown' WHERE id=? AND state IN ('reserved','running')",
                )
                .bind(op)
                .execute(tx)
                .await
            })
            .await;
        });
    }
    Ok(receipt)
}
