//! Reserve a Code Mode Leader graph turn when Build worktrees become ready.
use reylo::sqlx::{self, SqliteConnection};
use serde_json::{Value, json};

pub(crate) async fn reserve(tx: &mut SqliteConnection, mid: &str, bid: &str) -> sqlx::Result<()> {
    sqlx::query("INSERT OR IGNORE INTO slice_generations(build_id,operation_id,state)
       SELECT b.build_id,?3,'planning' FROM build_authorizations b
       JOIN mission_delivery_gate g USING(build_id,mission_id) WHERE b.mission_id=?1 AND b.build_id=?2 AND b.state='ready'
       AND b.revision=g.approved_revision AND b.revision=g.spec_revision")
        .bind(mid)
        .bind(bid)
        .bind(uuid::Uuid::new_v4().to_string())
        .execute(tx)
        .await?;
    Ok(())
}
pub(crate) async fn settle(
    db: &mut SqliteConnection,
    turn: &str,
    success: bool,
    launch: Option<&Value>,
) -> sqlx::Result<()> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT build_id,mission_id FROM slice_generations JOIN build_authorizations USING(build_id)
         WHERE operation_id=? AND slice_generations.state='planning'",
    ).bind(turn).fetch_optional(&mut *db).await?;
    let Some((build, mission)) = row else {
        return Ok(());
    };
    let current = sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM mission_delivery_gate g JOIN build_authorizations b USING(build_id,mission_id)
        LEFT JOIN lifecycle_state s USING(build_id) WHERE b.build_id=?1 AND b.mission_id=?2 AND b.revision=g.approved_revision AND b.revision=g.spec_revision AND b.state='ready'
        AND coalesce(s.phase,'build')='build' AND coalesce(s.resume_required,0)=0 AND s.review_id IS NULL AND s.blocker IS NULL)")
        .bind(build).bind(&mission).fetch_one(&mut *db).await?;
    if success
        && current
        && let Some(launch) = launch
    {
        let graph = json!({"slices":launch["slices"]}).to_string();
        sqlx::query("UPDATE slice_generations SET state='ready',graph=? WHERE operation_id=? AND state='planning'")
            .bind(graph).bind(turn).execute(&mut *db).await?;
        sqlx::query("UPDATE specify_operations SET payload=json_set(payload,'$.launch',json(?1)) WHERE kind='turn' AND result_key=?2 AND mission_id=?3")
            .bind(launch.to_string()).bind(turn).bind(mission).execute(db).await?;
    } else {
        sqlx::query(
            "UPDATE slice_generations
             SET state=CASE WHEN t.error='host_interrupted' THEN 'interrupted' ELSE 'failed' END,
                 error_code=CASE WHEN t.error='host_interrupted' THEN 'host_interrupted' ELSE 'planning_failed' END
             FROM specify_turns t
             WHERE operation_id=?1 AND t.turn_id=?1 AND slice_generations.state='planning'",
        ).bind(turn).execute(db).await?;
    }
    Ok(())
}
