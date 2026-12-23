//! An explicit human recovery turn can queue one retry of the failure it saw.
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::{Mission, MissionTurn, RetryBuildPreparation};
use serde_json::{Value, json};

const CAPTURE_SQL: &str = "SELECT build_id FROM leader_build_recovery WHERE turn_id=?";
const CURRENT_SQL: &str =
    "SELECT EXISTS(SELECT 1 FROM leader_build_recovery r JOIN specify_turns t USING(turn_id)
     JOIN build_authorizations b USING(build_id,mission_id)
     JOIN mission_delivery_gate g USING(build_id,mission_id)
     LEFT JOIN lifecycle_state s USING(build_id)
     WHERE r.turn_id=?1 AND b.build_id=?2 AND b.mission_id=?3
       AND t.state='running' AND t.cancel_requested=0 AND t.selection=?4
       AND t.revision_at_submit=b.revision AND b.revision=g.spec_revision
       AND b.revision=g.approved_revision AND coalesce(s.phase,'build')='build'
       AND b.state IN ('failed','interrupted')
       AND r.operation_count=(SELECT count(*) FROM build_operations WHERE build_id=b.build_id))";

#[derive(Clone)]
pub(crate) struct Access {
    mission: String,
    turn: String,
    build: String,
}

impl Access {
    pub(crate) async fn capture_sqlx(
        c: &mut SqliteConnection,
        mission: &Mission,
        turn: &MissionTurn,
    ) -> sqlx::Result<Option<Self>> {
        let build: Option<String> = sqlx::query_scalar(CAPTURE_SQL)
            .bind(&turn.turn_id)
            .fetch_optional(c)
            .await?;
        Ok(build.map(|build| Self {
            mission: mission.mission_id.clone(),
            turn: turn.turn_id.clone(),
            build,
        }))
    }

    pub(crate) async fn current_sqlx(
        &self,
        c: &mut SqliteConnection,
        selection: &str,
    ) -> sqlx::Result<bool> {
        sqlx::query_scalar(CURRENT_SQL)
            .bind(&self.turn)
            .bind(&self.build)
            .bind(&self.mission)
            .bind(selection)
            .fetch_one(c)
            .await
    }

    pub(crate) async fn retry_sqlx(&self, c: &mut SqliteConnection) -> sqlx::Result<Value> {
        let op = RetryBuildPreparation {
            request_id: self.turn.clone(),
            expected_build_id: self.build.clone(),
        };
        let payload = super::store::encode(&op)
            .map_err(|_| sqlx::Error::Protocol("invalid retry payload".into()))?;
        super::store::stage_retry_sqlx(c, &op, &payload)
            .await
            .map_err(|_| sqlx::Error::Protocol("retry stage failed".into()))?;
        Ok(json!({"status":"queued","build_id":self.build}))
    }
}
