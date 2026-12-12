use sakti_protocol::{
    EXPLORATIONS_PATH, Exploration, ExplorationHttpError, ExplorationHttpErrorCode, PlanTurn,
    PlanTurnErrorCode, PlanTurnStatus,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, from_str, to_value};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/protocol/exploration/",
            $name
        ))
    };
}

fn round_trip<T: DeserializeOwned + Serialize>(fixture: &str) -> T {
    let expected: Value = from_str(fixture).unwrap();
    let decoded: T = from_str(fixture).unwrap();
    assert_eq!(to_value(&decoded).unwrap(), expected);
    decoded
}

#[test]
fn exploration_records_round_trip_with_explicit_nulls() {
    let running: Exploration = round_trip(fixture!("running.json"));
    assert_eq!(running.status, PlanTurnStatus::Running);
    assert!(running.findings_text.is_empty());
    assert!(running.error_code.is_none());
    assert!(running.error_project_id.is_none());
    assert!(
        running
            .project_scope
            .iter()
            .all(|project| project.commit.is_none())
    );

    let completed: Exploration = round_trip(fixture!("completed.json"));
    assert_eq!(completed.status, PlanTurnStatus::Completed);
    assert_eq!(completed.project_scope.len(), 2);
    assert!(!completed.findings_text.is_empty());
    assert!(completed.error_code.is_none());
    assert!(completed.error_project_id.is_none());
    assert!(
        completed
            .project_scope
            .iter()
            .all(|project| project.commit.is_some())
    );

    let failed: Exploration = round_trip(fixture!("failed.json"));
    assert_eq!(failed.status, PlanTurnStatus::Failed);
    assert_eq!(
        failed.error_code,
        Some(PlanTurnErrorCode::ProjectUnavailable)
    );
    assert_eq!(
        failed.error_project_id.as_deref(),
        Some(failed.project_scope[1].project_id.as_str())
    );
    assert!(!failed.findings_text.is_empty());
    assert!(failed.project_scope[0].commit.is_some());
    assert!(failed.project_scope[1].commit.is_none());

    let interrupted: Exploration = round_trip(fixture!("interrupted.json"));
    assert_eq!(interrupted.status, PlanTurnStatus::Interrupted);
    assert_eq!(
        interrupted.error_code,
        Some(PlanTurnErrorCode::HostInterrupted)
    );
    assert!(interrupted.error_project_id.is_none());
    assert!(!interrupted.findings_text.is_empty());
    assert_eq!(interrupted.project_scope, failed.project_scope);
}

#[test]
fn scoped_plan_turn_links_the_matching_record() {
    let turn: PlanTurn = round_trip(fixture!("scoped-turn.json"));
    let exploration: Exploration = from_str(fixture!("completed.json")).unwrap();

    assert_eq!(
        turn.exploration_id.as_deref(),
        Some(exploration.exploration_id.as_str())
    );
    assert_eq!(turn.request_id, exploration.request_id);
    assert_eq!(turn.status, exploration.status);
    assert_eq!(turn.project_scope, exploration.project_scope);
    assert_eq!(turn.assistant_text, exploration.findings_text);
}

#[test]
fn legacy_plan_turn_normalizes_to_explicit_null() {
    let current: PlanTurn = round_trip(fixture!("unscoped-turn.json"));
    let legacy = fixture!("legacy-turn.json");
    let before: Value = from_str(legacy).unwrap();
    assert!(before.get("exploration_id").is_none());

    let decoded: PlanTurn = from_str(legacy).unwrap();
    assert!(decoded.exploration_id.is_none());
    assert!(decoded.project_scope.is_empty());
    assert_eq!(decoded, current);
    let expected: Value = from_str(fixture!("unscoped-turn.json")).unwrap();
    assert_eq!(to_value(decoded).unwrap(), expected);
}

#[test]
fn planned_lookup_errors_round_trip() {
    assert_eq!(EXPLORATIONS_PATH, "/v1/explorations");
    for (body, expected) in [
        (
            fixture!("invalid-request.json"),
            ExplorationHttpErrorCode::InvalidRequest,
        ),
        (
            fixture!("not-found.json"),
            ExplorationHttpErrorCode::ExplorationNotFound,
        ),
        (
            fixture!("store-unavailable.json"),
            ExplorationHttpErrorCode::StoreUnavailable,
        ),
    ] {
        let error: ExplorationHttpError = round_trip(body);
        assert_eq!(error.code, expected);
    }
}

#[test]
fn serde_rejects_invalid_structure_and_missing_required_text() {
    for input in [
        fixture!("invalid-status.json"),
        fixture!("invalid-scope-type.json"),
        fixture!("missing-findings.json"),
    ] {
        assert!(
            from_str::<Exploration>(input).is_err(),
            "accepted fixture: {input}"
        );
    }
}

#[test]
fn serde_does_not_enforce_semantic_validation() {
    // The Client must independently reject these inputs. The derived DTO can
    // carry strings and known enum variants without checking their meanings.
    for input in [
        fixture!("invalid-id.json"),
        fixture!("invalid-state.json"),
        fixture!("invalid-member.json"),
    ] {
        let _: Exploration = round_trip(input);
    }
}
