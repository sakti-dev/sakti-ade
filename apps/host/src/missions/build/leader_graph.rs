//! Reserve a Code Mode Leader graph turn when Build worktrees become ready.
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

pub(crate) fn reserve(tx: &Transaction<'_>, mid: &str, bid: &str) -> rusqlite::Result<()> {
    tx.execute("INSERT OR IGNORE INTO slice_generations(build_id,operation_id,state)
       SELECT b.build_id,?3,'planning' FROM build_authorizations b
       JOIN mission_delivery_gate g USING(build_id,mission_id) WHERE b.mission_id=?1 AND b.build_id=?2 AND b.state='ready'
       AND b.revision=g.approved_revision AND b.revision=g.spec_revision",
       params![mid,bid,uuid::Uuid::new_v4().to_string()])?;
    Ok(())
}
pub(crate) fn next(c: &Connection) -> rusqlite::Result<Option<(String, String, String)>> {
    c.query_row("SELECT b.mission_id,g.operation_id,b.build_id FROM slice_generations g JOIN build_authorizations b USING(build_id)
       JOIN mission_approvals a USING(mission_id) JOIN mission_delivery_gate d USING(mission_id,build_id)
       LEFT JOIN lifecycle_state s USING(build_id) WHERE g.state='planning' AND b.state='ready'
       AND d.spec_revision=b.revision AND d.approved_revision=b.revision
       AND coalesce(s.phase,'build')='build' AND coalesce(s.resume_required,0)=0 AND s.review_id IS NULL AND s.blocker IS NULL
       AND NOT EXISTS(SELECT 1 FROM specify_turns t WHERE t.turn_id=g.operation_id OR (t.mission_id=b.mission_id AND t.state IN ('queued','running')))
       ORDER BY a.sequence LIMIT 1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()
}
pub(crate) fn settle(
    c: &Connection,
    turn: &str,
    success: bool,
    launch: Option<&Value>,
) -> rusqlite::Result<()> {
    let Some((build,mission))=c.query_row("SELECT build_id,mission_id FROM slice_generations JOIN build_authorizations USING(build_id) WHERE operation_id=? AND slice_generations.state='planning'",[turn],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional()?else{return Ok(())};
    let current=c.query_row("SELECT EXISTS(SELECT 1 FROM mission_delivery_gate g JOIN build_authorizations b USING(build_id,mission_id)
        LEFT JOIN lifecycle_state s USING(build_id) WHERE b.build_id=?1 AND b.mission_id=?2 AND b.revision=g.approved_revision AND b.revision=g.spec_revision AND b.state='ready'
        AND coalesce(s.phase,'build')='build' AND coalesce(s.resume_required,0)=0 AND s.review_id IS NULL AND s.blocker IS NULL)",params![build,mission],|r|r.get::<_,bool>(0))?;
    if success
        && current
        && let Some(launch) = launch
    {
        let graph = json!({"slices":launch["slices"]}).to_string();
        c.execute("UPDATE slice_generations SET state='ready',graph=? WHERE operation_id=? AND state='planning'",params![graph,turn])?;
        c.execute("UPDATE specify_operations SET payload=json_set(payload,'$.launch',json(?1)) WHERE kind='turn' AND result_key=?2 AND mission_id=?3",params![launch.to_string(),turn,mission])?;
    } else {
        c.execute(
            "UPDATE slice_generations
             SET state=CASE WHEN t.error='host_interrupted' THEN 'interrupted' ELSE 'failed' END,
                 error_code=CASE WHEN t.error='host_interrupted' THEN 'host_interrupted' ELSE 'planning_failed' END
             FROM specify_turns t
             WHERE operation_id=?1 AND t.turn_id=?1 AND slice_generations.state='planning'",
            [turn],
        )?;
    }
    Ok(())
}
