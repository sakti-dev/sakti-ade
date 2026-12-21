use sakti_protocol::{
    PLAN_PATH, PLAN_TURNS_PATH, PlanHttpError, PlanHttpErrorCode, PlanProject, PlanSnapshot,
    PlanTurn, PlanTurnErrorCode, PlanTurnStatus, SubmitPlanTurn,
};
use serde_json::{json, to_value};

const ID: &str = "eb03fdb1-9449-4e94-8808-21b6725767ad";

#[test]
fn snapshots_and_submission_match_the_client_contract() {
    assert_eq!(PLAN_PATH, "/v1/plan");
    assert_eq!(PLAN_TURNS_PATH, "/v1/plan/turns");
    assert_eq!(
        to_value(PlanSnapshot {
            turns: vec![],
            models: None
        })
        .unwrap(),
        json!({"turns": []})
    );
    let submit = SubmitPlanTurn {
        request_id: ID.into(),
        text: "  Cedar\n".into(),
        project_ids: Vec::new(),
        agent_selection: None,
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
            models: None,
            turns: vec![PlanTurn {
                runtime_operation_id: None,
                request_id: ID.into(),
                user_text: "  Cedar\n".into(),
                assistant_text: reply.into(),
                status,
                error_code: error,
                project_scope: Vec::new(),
                error_project_id: None,
                exploration_id: None,
                agent_selection: None,
                activity: None,
            }],
        };
        let expected = json!({"turns": [{
            "request_id": ID,
            "user_text": "  Cedar\n",
            "assistant_text": reply,
            "status": status_wire,
            "error_code": error_wire,
            "project_scope": [],
            "exploration_id": null,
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
        (UnknownProject, "unknown_project"),
        (AgentSelectionUnavailable, "agent_selection_unavailable"),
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

#[test]
fn old_turns_and_empty_scope_are_backward_compatible() {
    let old_turn = json!({
        "request_id": ID, "user_text": "Hi", "assistant_text": "Hello",
        "status": "completed", "error_code": null
    });
    let decoded: PlanTurn = serde_json::from_value(old_turn.clone()).unwrap();
    assert!(decoded.project_scope.is_empty());
    assert_eq!(decoded.error_project_id, None);
    assert_eq!(decoded.exploration_id, None);
    let mut current = old_turn;
    current["project_scope"] = json!([]);
    current["exploration_id"] = json!(null);
    assert_eq!(to_value(decoded).unwrap(), current);

    let old = json!({"request_id":ID,"text":"Hi"});
    let explicit = json!({"request_id":ID,"text":"Hi","project_ids":[]});
    assert_eq!(
        serde_json::from_value::<SubmitPlanTurn>(old).unwrap(),
        serde_json::from_value::<SubmitPlanTurn>(explicit).unwrap()
    );
}

#[test]
fn scoped_turns_carry_provenance_without_checkout_paths() {
    let a = "e2cf15d2-fe02-41b3-8dbc-220fe9362009";
    let b = "f0fd10e2-59d4-45f4-ab91-eaf603efa015";
    let sha = "6dbf7cf14756e148433078d0105e0f93f98288a8";
    let request = SubmitPlanTurn {
        request_id: ID.into(),
        text: "Compare".into(),
        project_ids: vec![a.into(), b.into()],
        agent_selection: None,
    };
    assert_eq!(
        to_value(request).unwrap(),
        json!({"request_id":ID,"text":"Compare","project_ids":[a,b]})
    );
    let expected = json!({
        "request_id":ID, "user_text":"Compare", "assistant_text":"",
        "status":"failed", "error_code":"project_unavailable", "error_project_id":b,
        "exploration_id": null,
        "project_scope":[
            {"project_id":a,"name":"Service","commit":sha},
            {"project_id":b,"name":"Desktop","commit":null}
        ]
    });
    let turn: PlanTurn = serde_json::from_value(expected.clone()).unwrap();
    assert_eq!(turn.error_code, Some(PlanTurnErrorCode::ProjectUnavailable));
    assert_eq!(turn.error_project_id.as_deref(), Some(b));
    assert_eq!(
        turn.project_scope[0],
        PlanProject {
            project_id: a.into(),
            name: "Service".into(),
            commit: Some(sha.into()),
        }
    );
    assert_eq!(turn.project_scope[1].commit, None);
    assert_eq!(to_value(turn).unwrap(), expected);
}
