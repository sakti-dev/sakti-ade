use sakti_protocol::{
    PLAN_PATH, PLAN_TURNS_PATH, PlanHttpError, PlanHttpErrorCode, PlanSnapshot, PlanTurn,
    PlanTurnErrorCode, PlanTurnStatus, SubmitPlanTurn,
};
use serde_json::{json, to_value};

const ID: &str = "eb03fdb1-9449-4e94-8808-21b6725767ad";

#[test]
fn snapshots_and_submission_match_the_client_contract() {
    assert_eq!(PLAN_PATH, "/v1/plan");
    assert_eq!(PLAN_TURNS_PATH, "/v1/plan/turns");
    assert_eq!(
        to_value(PlanSnapshot { turns: vec![] }).unwrap(),
        json!({"turns": []})
    );
    let submit = SubmitPlanTurn {
        request_id: ID.into(),
        text: "  Cedar\n".into(),
    };
    let body = json!({"request_id": ID, "text": "  Cedar\n"});
    assert_eq!(to_value(&submit).unwrap(), body);
    assert_eq!(
        serde_json::from_value::<SubmitPlanTurn>(body).unwrap(),
        submit
    );

    use PlanTurnErrorCode::*;
    use PlanTurnStatus::*;
    for (status, error, status_wire, error_wire, reply) in [
        (Running, None, "running", json!(null), ""),
        (Completed, None, "completed", json!(null), "Cedar"),
        (
            Failed,
            Some(HarnessUnavailable),
            "failed",
            json!("harness_unavailable"),
            "",
        ),
        (
            Failed,
            Some(HarnessAuthRequired),
            "failed",
            json!("harness_auth_required"),
            "",
        ),
        (
            Failed,
            Some(HarnessFailed),
            "failed",
            json!("harness_failed"),
            "partial",
        ),
        (
            Failed,
            Some(HarnessTimeout),
            "failed",
            json!("harness_timeout"),
            "partial",
        ),
        (
            Failed,
            Some(ReplyTooLarge),
            "failed",
            json!("reply_too_large"),
            "partial",
        ),
        (
            Interrupted,
            Some(HostInterrupted),
            "interrupted",
            json!("host_interrupted"),
            "partial",
        ),
    ] {
        let snapshot = PlanSnapshot {
            turns: vec![PlanTurn {
                request_id: ID.into(),
                user_text: "  Cedar\n".into(),
                assistant_text: reply.into(),
                status,
                error_code: error,
            }],
        };
        let expected = json!({"turns": [{
            "request_id": ID,
            "user_text": "  Cedar\n",
            "assistant_text": reply,
            "status": status_wire,
            "error_code": error_wire,
        }]});
        assert_eq!(to_value(&snapshot).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<PlanSnapshot>(expected).unwrap(),
            snapshot
        );
    }
}

#[test]
fn http_errors_have_one_typed_code() {
    use PlanHttpErrorCode::*;
    for (code, wire) in [
        (InvalidRequest, "invalid_request"),
        (RequestTooLarge, "request_too_large"),
        (RequestIdConflict, "request_id_conflict"),
        (TurnInProgress, "turn_in_progress"),
        (StoreUnavailable, "store_unavailable"),
    ] {
        let expected = json!({"code": wire});
        let error = PlanHttpError { code };
        assert_eq!(to_value(error).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<PlanHttpError>(expected).unwrap(),
            error
        );
    }
}
