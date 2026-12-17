//! An explicit human recovery turn can queue one retry of the failure it saw.
use rusqlite::{Connection, OptionalExtension, params};
use sakti_protocol::{Mission, MissionTurn, RetryBuildPreparation};
use serde_json::{Value, json};

#[derive(Clone)]
pub(crate) struct Access {
    mission: String,
    turn: String,
    build: String,
}

impl Access {
    pub(crate) fn capture(
        c: &Connection,
        mission: &Mission,
        turn: &MissionTurn,
    ) -> rusqlite::Result<Option<Self>> {
        let build = c
            .query_row(
                "SELECT build_id FROM leader_build_recovery WHERE turn_id=?",
                [&turn.turn_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(build.map(|build| Self {
            mission: mission.mission_id.clone(),
            turn: turn.turn_id.clone(),
            build,
        }))
    }

    pub(crate) fn current(&self, c: &Connection, selection: &str) -> rusqlite::Result<bool> {
        c.query_row(
            "SELECT EXISTS(SELECT 1 FROM leader_build_recovery r JOIN specify_turns t USING(turn_id)
             JOIN build_authorizations b USING(build_id,mission_id)
             JOIN mission_delivery_gate g USING(build_id,mission_id)
             LEFT JOIN lifecycle_state s USING(build_id)
             WHERE r.turn_id=?1 AND b.build_id=?2 AND b.mission_id=?3
               AND t.state='running' AND t.cancel_requested=0 AND t.selection=?4
               AND t.revision_at_submit=b.revision AND b.revision=g.spec_revision
               AND b.revision=g.approved_revision AND coalesce(s.phase,'build')='build'
               AND b.state IN ('failed','interrupted')
               AND r.operation_count=(SELECT count(*) FROM build_operations WHERE build_id=b.build_id))",
            params![self.turn,self.build,self.mission,selection],
            |row| row.get(0),
        )
    }

    pub(crate) fn retry(&self, c: &rusqlite::Transaction<'_>) -> rusqlite::Result<Value> {
        let op = RetryBuildPreparation {
            request_id: self.turn.clone(),
            expected_build_id: self.build.clone(),
        };
        let payload = super::store::encode(&op).map_err(|_| rusqlite::Error::InvalidQuery)?;
        super::store::stage_retry(c, &op, &payload)?;
        Ok(json!({"status":"queued","build_id":self.build}))
    }
}
