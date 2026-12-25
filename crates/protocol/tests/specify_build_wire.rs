use sakti_protocol::{
    ApproveBuild, ApproveSpecification, BuildConflict, BuildPreparation, BuildPreview,
    CancelMissionTurn, MissionConversation, MissionSpecification, MissionTurn,
    RetryBuildPreparation, SaveSpecification, SpecificationConflict, SubmitMissionTurn,
    VerificationCheck, VerificationCheckSource,
};
use serde::{Serialize, de::DeserializeOwned};
fn round_trip<T: DeserializeOwned + Serialize>(raw: &str) {
    let json: serde_json::Value = serde_json::from_str(raw).unwrap();
    let typed: T = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(typed).unwrap(), json);
}

#[test]
fn specify_conversation() {
    round_trip::<MissionConversation>(include_str!(
        "../../../tests/fixtures/protocol/specify/conversation.json"
    ));
}

#[test]
fn specify_submit() {
    round_trip::<SubmitMissionTurn>(include_str!(
        "../../../tests/fixtures/protocol/specify/submit.json"
    ));
}

#[test]
fn specify_cancel() {
    round_trip::<CancelMissionTurn>(include_str!(
        "../../../tests/fixtures/protocol/specify/cancel.json"
    ));
}

#[test]
fn specify_spec_empty() {
    round_trip::<MissionSpecification>(include_str!(
        "../../../tests/fixtures/protocol/specify/spec-empty.json"
    ));
}

#[test]
fn specify_specification() {
    round_trip::<MissionSpecification>(include_str!(
        "../../../tests/fixtures/protocol/specify/specification.json"
    ));
}

#[test]
fn specify_save_spec() {
    round_trip::<SaveSpecification>(include_str!(
        "../../../tests/fixtures/protocol/specify/save-spec.json"
    ));
}

#[test]
fn verification_check_source_preserves_legacy_wire_and_rejects_unknown_sources() {
    let legacy = r#"{"script":"scripts/check.sh"}"#;
    round_trip::<VerificationCheck>(legacy);
    let parsed: VerificationCheck = serde_json::from_str(legacy).unwrap();
    assert_eq!(parsed.source, VerificationCheckSource::PinnedBase);

    round_trip::<VerificationCheck>(r#"{"script":"scripts/check.sh","source":"mission_worktree"}"#);
    assert!(
        serde_json::from_str::<VerificationCheck>(
            r#"{"script":"scripts/check.sh","source":"registered_checkout"}"#
        )
        .is_err()
    );
}

#[test]
fn specify_approve_spec() {
    round_trip::<ApproveSpecification>(include_str!(
        "../../../tests/fixtures/protocol/specify/approve-spec.json"
    ));
}

#[test]
fn specify_stale_spec() {
    round_trip::<SpecificationConflict>(include_str!(
        "../../../tests/fixtures/protocol/specify/stale-spec.json"
    ));
}

#[test]
fn build_preview() {
    round_trip::<BuildPreview>(include_str!(
        "../../../tests/fixtures/protocol/build/preview.json"
    ));
}

#[test]
fn build_approve() {
    round_trip::<ApproveBuild>(include_str!(
        "../../../tests/fixtures/protocol/build/approve.json"
    ));
}

#[test]
fn build_retry() {
    round_trip::<RetryBuildPreparation>(include_str!(
        "../../../tests/fixtures/protocol/build/retry.json"
    ));
}

#[test]
fn specify_turn_completed() {
    round_trip::<MissionTurn>(include_str!(
        "../../../tests/fixtures/protocol/specify/turn-completed.json"
    ));
}

#[test]
fn specify_turn_failed() {
    round_trip::<MissionTurn>(include_str!(
        "../../../tests/fixtures/protocol/specify/turn-failed.json"
    ));
}

#[test]
fn specify_turn_interrupted() {
    round_trip::<MissionTurn>(include_str!(
        "../../../tests/fixtures/protocol/specify/turn-interrupted.json"
    ));
}

#[test]
fn specify_turn_cancelled() {
    round_trip::<MissionTurn>(include_str!(
        "../../../tests/fixtures/protocol/specify/turn-cancelled.json"
    ));
}

#[test]
fn build_preparing() {
    round_trip::<BuildPreparation>(include_str!(
        "../../../tests/fixtures/protocol/build/preparing.json"
    ));
}

#[test]
fn build_ready() {
    round_trip::<BuildPreparation>(include_str!(
        "../../../tests/fixtures/protocol/build/ready.json"
    ));
}

#[test]
fn build_partial_failure() {
    round_trip::<BuildPreparation>(include_str!(
        "../../../tests/fixtures/protocol/build/partial-failure.json"
    ));
}

#[test]
fn build_base_changed() {
    round_trip::<BuildConflict>(include_str!(
        "../../../tests/fixtures/protocol/build/base-changed.json"
    ));
}

#[test]
fn build_approval_uses_exact_specification_and_scope() {
    let preview: BuildPreview = serde_json::from_str(include_str!(
        "../../../tests/fixtures/protocol/build/preview.json"
    ))
    .unwrap();
    let request: ApproveBuild = serde_json::from_str(include_str!(
        "../../../tests/fixtures/protocol/build/approve.json"
    ))
    .unwrap();
    assert_eq!(
        request.specification_revision,
        preview.specification.revision
    );
    assert_eq!(request.projects, preview.projects);
    let failure: BuildPreparation = serde_json::from_str(include_str!(
        "../../../tests/fixtures/protocol/build/partial-failure.json"
    ))
    .unwrap();
    assert_eq!(
        failure.projects[0].status,
        sakti_protocol::WorktreePreparationStatus::Ready
    );
    assert_eq!(
        failure.projects[1].status,
        sakti_protocol::WorktreePreparationStatus::Failed
    );
}

#[test]
fn managed_install_and_preflight_fixtures_round_trip() {
    round_trip::<sakti_protocol::InstallAgentRequest>(include_str!(
        "../../../tests/fixtures/protocol/adapters/install.json"
    ));
    round_trip::<sakti_protocol::AgentInstallation>(include_str!(
        "../../../tests/fixtures/protocol/adapters/not-installed.json"
    ));
    round_trip::<sakti_protocol::AgentInstallation>(include_str!(
        "../../../tests/fixtures/protocol/adapters/installing.json"
    ));
    round_trip::<sakti_protocol::AgentInstallation>(include_str!(
        "../../../tests/fixtures/protocol/adapters/failed-update.json"
    ));
    round_trip::<sakti_protocol::AgentProbe>(include_str!(
        "../../../tests/fixtures/protocol/adapters/auth-required.json"
    ));
    round_trip::<sakti_protocol::AgentProbe>(include_str!(
        "../../../tests/fixtures/protocol/adapters/policy-unsupported.json"
    ));
}
