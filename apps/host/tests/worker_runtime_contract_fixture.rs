//! Serialization coverage for the boundary shared by independently run Dot tasks.
#[allow(dead_code, reason = "Standalone test of the cross-task wire format")]
#[path = "../src/worker_runtime_contract.rs"]
mod worker_runtime_contract;

use serde_json::Value;
use worker_runtime_contract::{CapabilityCatalog, Enforcement, Mode, PermissionProof, Resume};

#[test]
fn capability_and_permission_fixtures_round_trip() {
    let fixture: Value =
        serde_json::from_str(include_str!("worker_runtime_fixtures/cases.json")).unwrap();
    let catalog: CapabilityCatalog = serde_json::from_value(fixture["catalog"].clone()).unwrap();
    let policy = &catalog.providers[1].modes[0];
    assert_eq!(policy.mode, Mode::AskForApproval);
    assert_eq!(policy.enforcement, Enforcement::HostBridge);
    assert_eq!(policy.pending_action_resume, Resume::RequiresFreshApproval);
    assert!(!catalog.providers[1].ready);
    assert_eq!(serde_json::to_value(&catalog).unwrap(), fixture["catalog"]);

    let proof: PermissionProof = serde_json::from_value(fixture["proof"].clone()).unwrap();
    assert_ne!(proof.action_sha256, proof.context_sha256);
    let mut invalid = fixture["proof"].clone();
    invalid["allow"] = true.into();
    assert!(serde_json::from_value::<PermissionProof>(invalid).is_err());
}
