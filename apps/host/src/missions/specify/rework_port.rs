//! A verifier-owned, process-local grant, not a general chat transition. The
//! verifier still validates and publishes the result using its original CAS.
use crate::{
    db,
    lifecycle_contract::{ReviewFinding, ReviewInput, ReviewVerdict, SliceDeclaration},
    mission_verify::{Capture, ReworkRequest},
    missions::{approval::Missions, specify::Specify},
};
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::MissionTurnStatus;
use sakti_runtime_contract::{
    DispatchState, RunCompletion, RunErrorCode, RunEvent, RunFailure, RunPort,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
pub(crate) type ReworkMap = Arc<Mutex<HashMap<String, Arc<Rework>>>>;
type Validate = Arc<dyn Fn(&[SliceDeclaration]) -> bool + Send + Sync>;
pub(crate) struct Rework {
    pub result: Capture,
    pub validate: Validate,
    pub instructions: String,
    input: ReviewInput,
    findings: Vec<ReviewFinding>,
}
const CURRENT_QUERY: &str = "SELECT v.input_json,v.verdict_json FROM lifecycle_reviews v JOIN lifecycle_state s USING(build_id,round,review_id)
         JOIN verify_runs r USING(review_id) JOIN build_authorizations b USING(build_id) JOIN mission_delivery_gate g USING(build_id,mission_id)
         JOIN mission_approvals a USING(mission_id) WHERE r.run_id=?1 AND r.kind='leader' AND r.state='running'
         AND r.seq=(SELECT max(seq) FROM verify_runs WHERE review_id=v.review_id) AND v.review_id=?2 AND v.build_id=?3 AND v.round=?4
         AND b.mission_id=?5 AND b.state='ready' AND b.revision=?6 AND g.spec_revision=?6 AND g.approved_revision=?6
         AND a.selection_json=?7 AND s.phase='build' AND s.resume_required=0 AND s.blocker='verify_rework'";

impl Rework {
    fn matches_row(&self, input_json: &str, verdict_json: &str) -> bool {
        let input = serde_json::from_str::<ReviewInput>(input_json).ok();
        let findings = serde_json::from_str::<ReviewVerdict>(verdict_json).ok();
        input.as_ref() == Some(&self.input)
            && matches!(findings, Some(ReviewVerdict::Findings { findings }) if findings == self.findings)
    }

    pub async fn current_sqlx(
        &self,
        db: &mut SqliteConnection,
        run: &str,
        sel: &str,
    ) -> sqlx::Result<bool> {
        let i = &self.input;
        let k = &i.build;
        let row: Option<(String, String)> = sqlx::query_as(CURRENT_QUERY)
            .bind(run)
            .bind(&i.review_id)
            .bind(&k.build_id)
            .bind(i.round)
            .bind(&k.mission_id)
            .bind(k.spec_revision)
            .bind(sel)
            .fetch_optional(db)
            .await?;
        Ok(row
            .is_some_and(|(input_json, verdict_json)| self.matches_row(&input_json, &verdict_json)))
    }
}
pub(super) fn bind(
    map: ReworkMap,
    spec: Specify,
    missions: Missions,
    r: &ReworkRequest,
    validate: Validate,
) -> (RunPort, Capture) {
    let cap = Capture::default();
    let id = r.run_id.clone();
    let mid = r.build.mission_id.clone();
    let grant = Arc::new(Rework {
        result: cap.clone(),
        validate,
        instructions: serde_json::to_string(r).unwrap_or_default(),
        input: r.input.clone(),
        findings: r.findings.clone(),
    });
    let port: RunPort = Arc::new(move |req, out, stop| {
        let (grant, map, spec, missions, id, mid) = (
            grant.clone(),
            map.clone(),
            spec.clone(),
            missions.clone(),
            id.clone(),
            mid.clone(),
        );
        Box::pin(async move {
            let failed = |d| RunFailure {
                code: RunErrorCode::Protocol,
                dispatch: d,
            };
            if req.attempt_id != id
                || grant.instructions.is_empty()
                || grant.instructions.len() > 96 * 1024
            {
                return Err(failed(DispatchState::NotDispatched));
            }
            let mut conn =
                db::connect_sqlite(&req.data_dir.join("host.sqlite3"), db::Policy::Delivery)
                    .await
                    .map_err(|_| failed(DispatchState::NotDispatched))?;
            if !grant
                .current_sqlx(
                    &mut conn,
                    &id,
                    &serde_json::to_string(&req.selection)
                        .map_err(|_| failed(DispatchState::NotDispatched))?,
                )
                .await
                .map_err(|_| failed(DispatchState::NotDispatched))?
            {
                return Err(failed(DispatchState::NotDispatched));
            }
            drop(conn);
            let m = missions
                .lookup(mid)
                .await
                .map_err(|_| failed(DispatchState::NotDispatched))?;
            {
                let mut map = map
                    .lock()
                    .map_err(|_| failed(DispatchState::NotDispatched))?;
                if map.contains_key(&id) {
                    return Err(failed(DispatchState::NotDispatched));
                }
                map.insert(id.clone(), grant);
            }
            let result = spec
                .run_unified_leader_turn(m, "rework", id.clone(), req.selection, req.prompt, stop)
                .await;
            map.lock()
                .map_err(|_| failed(DispatchState::Dispatched))?
                .remove(&id);
            let turn = result.map_err(|_| RunFailure {
                code: RunErrorCode::ProviderFailed,
                dispatch: DispatchState::Dispatched,
            })?;
            let _ = out.send(RunEvent::TextDelta(turn.assistant_text)).await;
            if turn.status != MissionTurnStatus::Completed {
                // A turn that never finished cannot publish a staged decision:
                // report the runtime failure instead of a scope hold or an
                // evidence request the model may have staged before it died.
                return Err(RunFailure {
                    code: if turn.status == MissionTurnStatus::Cancelled {
                        RunErrorCode::Cancelled
                    } else {
                        RunErrorCode::ProviderFailed
                    },
                    dispatch: DispatchState::Dispatched,
                });
            }
            Ok(RunCompletion {
                provider_session_id: None,
            })
        })
    });
    (port, cap)
}
