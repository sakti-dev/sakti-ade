use sakti_protocol::{
    AgentCatalog, AgentPreferences, AgentProfile, AgentProfiles, ApprovalResult,
    ApproveMissionProposal, CreateAgentProfile, CreateMissionProposal, Mission, MissionProposal,
    MissionProposals, Missions, ProposalConflict, RecordAgentSelection, RetryMissionLeader,
    ReviseMissionProposal, UpdateAgentPreferences,
};
use serde::{Serialize, de::DeserializeOwned};
fn round_trip<T: DeserializeOwned + Serialize>(raw: &str) {
    let json: serde_json::Value = serde_json::from_str(raw).unwrap();
    let decoded: T = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), json);
}

#[test]
fn agent_catalog_empty() {
    round_trip::<AgentCatalog>(include_str!(
        "../../../tests/fixtures/protocol/agent/catalog-empty.json"
    ));
}

#[test]
fn agent_catalog() {
    round_trip::<AgentCatalog>(include_str!(
        "../../../tests/fixtures/protocol/agent/catalog.json"
    ));
}

#[test]
fn agent_profiles_empty() {
    round_trip::<AgentProfiles>(include_str!(
        "../../../tests/fixtures/protocol/agent/profiles-empty.json"
    ));
}

#[test]
fn agent_profile() {
    round_trip::<AgentProfile>(include_str!(
        "../../../tests/fixtures/protocol/agent/profile.json"
    ));
}

#[test]
fn agent_create_profile() {
    round_trip::<CreateAgentProfile>(include_str!(
        "../../../tests/fixtures/protocol/agent/create-profile.json"
    ));
}

#[test]
fn agent_preferences() {
    round_trip::<AgentPreferences>(include_str!(
        "../../../tests/fixtures/protocol/agent/preferences.json"
    ));
}

#[test]
fn agent_update_preferences() {
    round_trip::<UpdateAgentPreferences>(include_str!(
        "../../../tests/fixtures/protocol/agent/update-preferences.json"
    ));
}

#[test]
fn agent_explicit_selection() {
    round_trip::<RecordAgentSelection>(include_str!(
        "../../../tests/fixtures/protocol/agent/explicit-selection.json"
    ));
}

#[test]
fn mission_create_proposal() {
    round_trip::<CreateMissionProposal>(include_str!(
        "../../../tests/fixtures/protocol/mission/create-proposal.json"
    ));
}

#[test]
fn mission_revise_proposal() {
    round_trip::<ReviseMissionProposal>(include_str!(
        "../../../tests/fixtures/protocol/mission/revise-proposal.json"
    ));
}

#[test]
fn mission_proposal() {
    round_trip::<MissionProposal>(include_str!(
        "../../../tests/fixtures/protocol/mission/proposal.json"
    ));
}

#[test]
fn mission_proposals() {
    round_trip::<MissionProposals>(include_str!(
        "../../../tests/fixtures/protocol/mission/proposals.json"
    ));
}

#[test]
fn mission_approve() {
    round_trip::<ApproveMissionProposal>(include_str!(
        "../../../tests/fixtures/protocol/mission/approve.json"
    ));
}

#[test]
fn mission_approval() {
    round_trip::<ApprovalResult>(include_str!(
        "../../../tests/fixtures/protocol/mission/approval.json"
    ));
}

#[test]
fn mission_mission() {
    round_trip::<Mission>(include_str!(
        "../../../tests/fixtures/protocol/mission/mission.json"
    ));
}

#[test]
fn mission_missions() {
    round_trip::<Missions>(include_str!(
        "../../../tests/fixtures/protocol/mission/missions.json"
    ));
}

#[test]
fn mission_retry() {
    round_trip::<RetryMissionLeader>(include_str!(
        "../../../tests/fixtures/protocol/mission/retry.json"
    ));
}

#[test]
fn mission_base_changed() {
    round_trip::<ProposalConflict>(include_str!(
        "../../../tests/fixtures/protocol/mission/base-changed.json"
    ));
}

#[test]
fn mission_leader_failed() {
    round_trip::<Mission>(include_str!(
        "../../../tests/fixtures/protocol/mission/leader-failed.json"
    ));
}

#[test]
fn mission_leader_interrupted() {
    round_trip::<Mission>(include_str!(
        "../../../tests/fixtures/protocol/mission/leader-interrupted.json"
    ));
}

#[test]
fn approval_links_and_default_selection_are_consistent() {
    let result: ApprovalResult = serde_json::from_str(include_str!(
        "../../../tests/fixtures/protocol/mission/approval.json"
    ))
    .unwrap();
    assert_eq!(
        result.proposal.mission_id.as_deref(),
        Some(result.mission.mission_id.as_str())
    );
    assert_eq!(result.proposal.proposal_id, result.mission.proposal_id);
    assert_eq!(result.proposal.revision, result.mission.proposal_revision);
    assert_eq!(result.proposal.projects, result.mission.projects);
    assert_eq!(result.proposal.brief, result.mission.brief);
    assert!(
        result
            .mission
            .leader_selection
            .configuration
            .model
            .is_none()
    );
    assert!(
        result
            .mission
            .leader_selection
            .configuration
            .options
            .is_empty()
    );
}
#[test]
fn invalid_enum_and_missing_object_are_rejected() {
    let mut json: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/protocol/mission/mission.json"
    ))
    .unwrap();
    json["phase"] = "unknown_phase".into();
    assert!(serde_json::from_value::<Mission>(json.clone()).is_err());
    json["phase"] = "specify".into();
    json.as_object_mut().unwrap().remove("leader_selection");
    assert!(serde_json::from_value::<Mission>(json).is_err());
}

#[test]
fn service_errors_round_trip() {
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-invalid_request.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-request_id_conflict.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-stale_revision.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-request_too_large.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-unknown_agent.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-agent_unavailable.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-unsupported_configuration.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-profile_mismatch.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-store_unavailable.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-profile_limit_reached.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-revision_exhausted.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-proposal_not_found.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-mission_not_found.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-origin_turn_not_found.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-leader_attempt_conflict.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-unknown_project.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-project_unavailable.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-base_unavailable.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-exploration_unavailable.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-origin_turn_not_completed.json"
    ));
    round_trip::<sakti_protocol::ServiceError>(include_str!(
        "../../../tests/fixtures/protocol/agent/error-selection_required.json"
    ));
}
