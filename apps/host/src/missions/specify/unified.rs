//! Keep origin and accepted phase next to the exact replay envelope, without changing
//! the v6 schema or treating historical rows as new mutation grants.
use super::{STORE, Specify, store};
use reylo::sqlx::{self, SqliteConnection};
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
const STAMP_GATE: &str =
    "SELECT spec_revision,build_id FROM mission_delivery_gate WHERE mission_id=?";
const STAMP_ROW: &str =
    "SELECT coalesce(s.phase,'build'),coalesce(s.version,1),s.review_id,coalesce(s.resume_required,0),s.blocker,b.state
     FROM build_authorizations b JOIN mission_delivery_gate g USING(build_id,mission_id)
     JOIN specify_approvals a ON a.mission_id=b.mission_id AND a.revision=b.revision
     LEFT JOIN lifecycle_state s USING(build_id)
     WHERE b.build_id=? AND b.mission_id=? AND b.revision=g.approved_revision AND b.revision=g.spec_revision";
const INTEGRATION_SCHEMA: &str =
    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='wi_operations')";
const CONFLICT: &str =
    "SELECT EXISTS(SELECT 1 FROM wi_operations o
     JOIN lifecycle_current_workers w USING(build_id,attempt_id,slice_id,project_id)
     WHERE o.build_id=? AND o.state='conflict'
       AND NOT EXISTS(SELECT 1 FROM wi_operations n WHERE n.attempt_id=o.attempt_id AND n.seq>o.seq))";
const MERGED: &str = "SELECT EXISTS(SELECT 1 FROM lifecycle_merged_projects WHERE build_id=?)";
const MERGE_SCHEMA: &str =
    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='mission_merge_operations')";
const MERGE_IN_FLIGHT: &str =
    "SELECT EXISTS(SELECT 1 FROM mission_merge_operations WHERE build_id=?1 AND state IN ('queued','running','recovering'))
     OR EXISTS(SELECT 1 FROM mission_merge_steps JOIN mission_merge_operations USING(operation_id)
               WHERE build_id=?1 AND mission_merge_steps.state IN ('merging','repairing','uncertain'))";

type StampRow = (String, i64, Option<String>, bool, Option<String>, String);

pub(crate) async fn stamp_sqlx(db: &mut SqliteConnection, mid: &str) -> sqlx::Result<Stamp> {
    let (revision, build): (u32, Option<String>) = sqlx::query_as(STAMP_GATE)
        .bind(mid)
        .fetch_optional(&mut *db)
        .await?
        .unwrap_or((0, None));
    let Some(build) = build else {
        return Ok(specify_stamp(revision));
    };
    let row: StampRow = sqlx::query_as(STAMP_ROW)
        .bind(&build)
        .bind(mid)
        .fetch_one(&mut *db)
        .await?;
    let conflict = row.0 == "build"
        && sqlx::query_scalar::<_, bool>(INTEGRATION_SCHEMA)
            .fetch_one(&mut *db)
            .await?
        && sqlx::query_scalar::<_, bool>(CONFLICT)
            .bind(&build)
            .fetch_one(&mut *db)
            .await?;
    let merged = sqlx::query_scalar::<_, bool>(MERGED)
        .bind(&build)
        .fetch_one(&mut *db)
        .await?;
    let merge_schema = sqlx::query_scalar::<_, bool>(MERGE_SCHEMA)
        .fetch_one(&mut *db)
        .await?;
    let merge_fenced = merged
        || has_merge_blocker(&row)
        || (merge_schema
            && sqlx::query_scalar::<_, bool>(MERGE_IN_FLIGHT)
                .bind(&build)
                .fetch_one(db)
                .await?);
    delivery_stamp(build, revision, row, conflict, merge_fenced)
        .ok_or_else(|| sqlx::Error::Protocol("Invalid Leader delivery phase or version".into()))
}

fn has_merge_blocker((_, _, _, _, blocker, _): &StampRow) -> bool {
    blocker
        .as_deref()
        .is_some_and(|blocker| blocker.starts_with("merge_"))
}

fn specify_stamp(revision: u32) -> Stamp {
    Stamp {
        phase: LeaderPhase::Specify,
        revision,
        build: None,
        version: 0,
        review: None,
        active: true,
        merge_fenced: false,
        preparation: String::new(),
        delivery_phase: "specify".into(),
    }
}

fn delivery_stamp(
    build: String,
    revision: u32,
    (raw, version, review, parked, blocker, prep): StampRow,
    conflict: bool,
    merge_fenced: bool,
) -> Option<Stamp> {
    let phase = match raw.as_str() {
        "build" if conflict => LeaderPhase::ConflictRecovery,
        "build" => LeaderPhase::Build,
        "verify" | "in_review" | "done" => LeaderPhase::Done,
        _ => return None,
    };
    Some(Stamp {
        phase,
        revision,
        build: Some(build),
        version: u64::try_from(version).ok()?,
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
pub(crate) fn tagged(payload: &str, source: &str, stamp: &Stamp) -> String {
    json!({"leader_request":payload,"source":source,"accepted":stamp}).to_string()
}
const ACCEPTED: &str =
    "SELECT o.payload FROM specify_turns t JOIN specify_operations o USING(mission_id,request_id)
     WHERE t.turn_id=? AND o.kind='turn' AND o.result_key=t.turn_id";

pub(crate) async fn accepted_sqlx(
    db: &mut SqliteConnection,
    id: &str,
) -> sqlx::Result<(String, Option<Stamp>)> {
    let raw: String = sqlx::query_scalar(ACCEPTED).bind(id).fetch_one(db).await?;
    parse_accepted(&raw).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

fn parse_accepted(raw: &str) -> serde_json::Result<(String, Option<Stamp>)> {
    let v: Value = serde_json::from_str(raw)?;
    Ok((
        v["source"].as_str().unwrap_or("legacy").into(),
        v.get("accepted")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?,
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
        let result = self.write_sqlx(move |db| Box::pin(async move {
            let stamp = stamp_sqlx(db, &mid2).await?;
            let op = store::Op {
                id: key.clone(),
                mission: mid2.clone(),
                kind: "turn",
                payload: json!({"source":source,"prompt":prompt,"selection":selection}).to_string(),
            };
            if let Some(previous) = op.replay_sqlx(db).await? {
                return if previous == key { Ok(()) } else { Err(STORE) };
            }
            if source == "kickoff" {
                let running = stamp.phase == LeaderPhase::Specify && sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM mission_attempts
                     WHERE mission_id=? AND attempt_id=? AND state='running')",
                )
                .bind(&mid2)
                .bind(&key)
                .fetch_one(&mut *db)
                .await?;
                if !running {
                    return Err(STORE);
                }
            } else {
                store::idle(db, &mission).await?;
            }
            sqlx::query(
                "INSERT INTO specify_turns(turn_id,mission_id,request_id,prompt,selection,revision_at_submit,state)
                 VALUES(?1,?2,?1,?3,?4,?5,'queued')",
            )
            .bind(&key)
            .bind(&mid2)
            .bind(&prompt)
            .bind(serde_json::to_string(&selection)?)
            .bind(stamp.revision)
            .execute(&mut *db)
            .await?;
            store::Op { payload: tagged(&op.payload, source, &stamp), ..op }
                .record_sqlx(db, &key)
                .await
        })).await;
        result.map_err(|e| e.code().to_owned())?;
        self.0.wake.notify_one();
        loop {
            let (m, k) = (mid.clone(), id.clone());
            let t = self
                .read_sqlx(async move |db| store::turn_sqlx(db, &m, &k).await)
                .await
                .map_err(|e| e.code().to_owned())?;
            match t.status {
                MissionTurnStatus::Queued | MissionTurnStatus::Running => (),
                _ => return Ok(t),
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(40)) => (),
                _ = async { drop(stop.wait_for(|s| *s).await); } => {
                    self.write_sqlx(move |db| Box::pin(async move {
                        sqlx::query(
                            "UPDATE specify_turns SET state='interrupted',error='host_interrupted',
                             dispatch_evidence='not_dispatched' WHERE turn_id=? AND state='queued'",
                        )
                        .bind(id)
                        .execute(db)
                        .await?;
                        Ok(())
                    })).await.map_err(|e| e.code().to_owned())?;
                    return Err("host_interrupted".into());
                }
            }
        }
    }
}
