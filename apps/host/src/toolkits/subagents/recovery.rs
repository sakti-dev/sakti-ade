use super::{
    continuity::{Live, assignment_parent_stamp_sqlx, existing, invalid_sqlx, uuid},
    *,
};
use crate::db::plan::RecoveryTarget;
use reylo::sqlx::{self, SqliteConnection};

const OBSERVE:&str="SELECT s.id,s.parent_scope,s.parent_id,a.current_attempt,a.selection_json,a.parent_stamp,x.state,x.witness,x.blocker,coalesce(json_extract(s.arguments,'$.parent_selection_snapshot'),a.selection_json),
    coalesce(json_extract(s.arguments,'$.background'),0)=1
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
    parent_selection: String,
    background: bool,
}
type RowTuple = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    bool,
);
fn row_from_tuple(t: RowTuple) -> Row {
    Row {
        id: t.0,
        scope: t.1,
        parent: t.2,
        op: t.3,
        selection: t.4,
        stamp: t.5,
        state: t.6,
        witness: t.7,
        reason: t.8,
        parent_selection: t.9,
        background: t.10,
    }
}
pub(super) async fn no_effects_sqlx(db: &mut SqliteConnection, op: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM codemode_runs WHERE scope='subagent' AND turn_id=?1)
         AND NOT EXISTS(SELECT 1 FROM conversation_tool_calls WHERE scope='subagent' AND turn_id=?1)
         AND NOT EXISTS(SELECT 1 FROM subagent_attempts x JOIN subagent_runs s ON s.id=x.child_id
             WHERE x.attempt_id=?1 AND (length(x.reply)>0 OR length(s.reply)>0 OR s.result_json IS NOT NULL))",
    )
    .bind(op)
    .fetch_one(db)
    .await
}
impl Row {
    async fn current_sqlx(&self, db: &mut SqliteConnection) -> sqlx::Result<bool> {
        Ok(uuid(&self.id)
            && uuid(&self.op)
            && !self.stamp.is_empty()
            && assignment_parent_stamp_sqlx(
                db,
                &self.scope,
                &self.parent,
                &self.parent_selection,
                self.background,
                false,
            )
            .await?
            .as_deref()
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
    async fn blocker_sqlx(
        &self,
        db: &mut SqliteConnection,
        live: Option<&Live>,
        proof: bool,
    ) -> sqlx::Result<Option<String>> {
        if self.state != "pre_offer" || !no_effects_sqlx(&mut *db, &self.op).await? {
            return Ok(Some(self.reason.clone().unwrap_or_else(|| {
                "The child may have received its prompt or called a tool. It cannot be replayed."
                    .into()
            })));
        }
        let Some(l) = live else {
            return Ok(Some(
                "The original parent call no longer owns a live delivery channel.".into(),
            ));
        };
        if l.stopped() || !l.pinned() || !l.durable_sqlx(db).await? {
            return Ok(Some(
                "The original assignment, checkout, or parent grant changed.".into(),
            ));
        }
        if !crate::agents::plan_runtime_enabled(db, &l.selection.configuration.agent_id).await? {
            return Ok(Some("The selected provider is disabled.".into()));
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
    let db_file = root.join("host.sqlite3");
    let rows: Vec<Row> = {
        let mut c = db::connect_sqlite(&db_file, db::Policy::Observation)
            .await
            .map_err(|_| "Child storage unavailable")?;
        sqlx::query_as::<_, RowTuple>(sqlx::AssertSqlSafe(format!("{OBSERVE} ORDER BY s.id")))
            .fetch_all(&mut c)
            .await
            .map_err(|_| "Child storage unavailable")?
            .into_iter()
            .map(row_from_tuple)
            .collect()
    };
    let mut out = Vec::new();
    for r in rows {
        let live = existing(&root, &r.id);
        let retained = match live {
            Some(l) if l.live().await => Some(l),
            _ => None,
        };
        // No open SQLite connection while validating git pins and provider metadata.
        let valid = tokio::task::spawn_blocking({
            let root = root.clone();
            let retained = retained.clone();
            let pre_offer = r.state == "pre_offer";
            let witness = r.witness.clone();
            let selection = r.selection.clone();
            move || {
                if !pre_offer || !retained.as_ref().is_some_and(|l| l.pins_available()) {
                    return false;
                }
                let Some(witness) = witness.as_deref() else {
                    return false;
                };
                let (Ok(p), Ok(s)) = (
                    serde_json::from_str::<PiPreOffer>(witness),
                    serde_json::from_str::<AgentSelection>(&selection),
                ) else {
                    return false;
                };
                s.configuration.agent_id == "pi"
                    && s.configuration.model.is_some()
                    && p.validate_role(&root, s.configuration.model.as_deref(), "subagent")
                        .is_ok()
            }
        })
        .await
        .map_err(|_| "Child storage interrupted")?;
        let mut c = db::connect_sqlite(&db_file, db::Policy::Observation)
            .await
            .map_err(|_| "Child storage unavailable")?;
        let latest = sqlx::query_as::<_, RowTuple>(sqlx::AssertSqlSafe(format!(
            "{OBSERVE} AND s.id=? AND a.current_attempt=?"
        )))
        .bind(&r.id)
        .bind(&r.op)
        .fetch_optional(&mut c)
        .await
        .map_err(|_| "Child storage unavailable")?
        .map(row_from_tuple);
        let Some(r) = latest else {
            continue;
        };
        if !r
            .current_sqlx(&mut c)
            .await
            .map_err(|_| "Child storage unavailable")?
        {
            continue;
        }
        let reason = r
            .blocker_sqlx(&mut c, retained.as_deref(), valid)
            .await
            .map_err(|_| "Child storage unavailable")?;
        out.push(
            json!({"scope":"subagent","mission_id":r.id,"attempt_id":r.op,"title":"Subagent",
            "state":if reason.is_some(){"blocked"}else{"resumable"},"reason":reason}),
        );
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
        let live = existing(&root, &target.mission_id);
        let live = match live {
            Some(l) if l.live().await => Some(l),
            _ => None,
        };
        let db_file = root.join("host.sqlite3");
        let old = {
            let mut c = db::connect_sqlite(&db_file, db::Policy::Delivery)
                .await
                .map_err(|_| "Child storage unavailable")?;
            sqlx::query_as::<_, RowTuple>(sqlx::AssertSqlSafe(format!(
                "{OBSERVE} AND s.id=? AND a.current_attempt=?"
            )))
            .bind(&target.mission_id)
            .bind(&target.attempt_id)
            .fetch_optional(&mut c)
            .await
            .map_err(|_| "Child storage unavailable")?
            .map(row_from_tuple)
        };
        let old_witness = old.as_ref().and_then(|o| o.witness.clone());
        let proof = tokio::task::spawn_blocking({
            let root = root.clone();
            let live = live.clone();
            move || {
                old.filter(|old| {
                    old.state == "pre_offer" && live.as_ref().is_some_and(|l| l.pins_available())
                })
                .and_then(|old| old.proof(&root))
            }
        })
        .await
        .map_err(|_| "Child storage interrupted")?;
        let receipt = |outcome: &str, reason: Option<String>| {
            json!({"scope":"subagent","mission_id":target.mission_id,
                "attempt_id":target.attempt_id,"outcome":outcome,"reason":reason})
        };
        let (receipt, launch) = db::write_sqlite(&db_file, db::Policy::Delivery, async |tx| {
            let member: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM workspace_recovery_requests r,json_each(r.targets) t
                 WHERE r.request_id=?1 AND json_extract(t.value,'$.scope')='subagent' AND json_extract(t.value,'$.mission_id')=?2
                 AND json_extract(t.value,'$.attempt_id')=?3)",
            )
            .bind(&request_id)
            .bind(&target.mission_id)
            .bind(&target.attempt_id)
            .fetch_one(&mut *tx)
            .await?;
            if !member {
                return Err(invalid_sqlx());
            }
            let cached: Option<(String, Option<String>)> = sqlx::query_as(
                "SELECT outcome,reason FROM workspace_recovery_results
                 WHERE request_id=? AND mission_id=? AND attempt_id=?",
            )
            .bind(&request_id)
            .bind(&target.mission_id)
            .bind(&target.attempt_id)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some((outcome, reason)) = cached {
                return Ok((receipt(&outcome, reason), None));
            }
            let latest = sqlx::query_as::<_, RowTuple>(sqlx::AssertSqlSafe(format!(
                "{OBSERVE} AND s.id=? AND a.current_attempt=?"
            )))
            .bind(&target.mission_id)
            .bind(&target.attempt_id)
            .fetch_optional(&mut *tx)
            .await?
            .map(row_from_tuple);
            let mut outcome = "stale";
            let mut reason = Some("The child or its parent is no longer current.".to_string());
            let mut launch = None;
            if let Some(r) = latest
                && r.current_sqlx(&mut *tx).await?
            {
                outcome = "blocked";
                let matched = proof.is_some() && old_witness == r.witness;
                reason = r.blocker_sqlx(&mut *tx, live.as_deref(), matched).await?;
                if reason.is_none() {
                    let next = Uuid::new_v4().to_string();
                    let changed = sqlx::query(
                        "UPDATE subagent_assignments SET current_attempt=?1 WHERE child_id=?2 AND current_attempt=?3 AND cancelled=0",
                    )
                    .bind(&next)
                    .bind(&r.id)
                    .bind(&r.op)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
                    if changed != 1 {
                        return Err(invalid_sqlx());
                    }
                    sqlx::query(
                        "INSERT INTO subagent_attempts(attempt_id,child_id,prior,state) VALUES(?,?,?,'admitted')",
                    )
                    .bind(&next)
                    .bind(&r.id)
                    .bind(&r.op)
                    .execute(&mut *tx)
                    .await?;
                    let updated = sqlx::query(
                        "UPDATE subagent_runs SET status='running',ended_ms=NULL WHERE id=? AND status='interrupted' AND result_json IS NULL",
                    )
                    .bind(&r.id)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
                    if updated != 1 {
                        return Err(invalid_sqlx());
                    }
                    launch = Some((next, proof.ok_or_else(invalid_sqlx)?));
                    outcome = "resumed";
                }
            }
            sqlx::query(
                "INSERT INTO workspace_recovery_results(request_id,mission_id,attempt_id,outcome,reason) VALUES(?,?,?,?,?)",
            )
            .bind(&request_id)
            .bind(&target.mission_id)
            .bind(&target.attempt_id)
            .bind(outcome)
            .bind(&reason)
            .execute(tx)
            .await?;
            Ok((receipt(outcome, reason), launch))
        })
        .await
        .map_err(|_| "Child storage unavailable")?;
        if let Some(next) = launch
            && let Some(l) = live
        {
            let _ = l.wake.send(next).await;
        }
        Ok(receipt)
    })
    .await
    .map_err(|_| "Child recovery owner interrupted".to_string())?
}
