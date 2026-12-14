//! Offline pin contract plus one opt-in live result, not six independent passes.
use serde_json::Value;
use std::{env, process::Command};

#[test]
fn matrix_matches_managed_pins_and_distinct_modes() {
    let pins = include_str!("../../../contracts/agents/registry-baseline.json");
    let registry: Value = serde_json::from_str(pins).unwrap();
    let matrix = include_str!("native_resume_conformance_fixtures/matrix.json");
    let cases: Vec<[String; 4]> = serde_json::from_str(matrix).unwrap();
    assert_eq!(cases.len(), 6);
    for ([agent, mode, acp, runtime], expected) in cases.iter().zip([
        ["codex", "full_access", "2.14.0", "0.176.0"],
        ["antigravity", "full_access", "1.5.29", "1.5.29"],
        ["mistral-vibe", "full_access", "3.2.1", "3.2.1"],
        ["pi", "full_access", "0.0.36", "0.99.0"],
        ["pi", "ask_for_approval", "0.0.36", "0.99.0"],
        ["pi", "accept_edits", "0.0.36", "0.99.0"],
    ]) {
        let row = [
            agent.as_str(),
            mode.as_str(),
            acp.as_str(),
            runtime.as_str(),
        ];
        assert_eq!(row, expected);
        let id = if agent == "mistral-vibe" {
            agent.clone()
        } else {
            format!("{agent}-acp")
        };
        let entry = registry["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == id)
            .unwrap();
        assert_eq!(entry["version"], acp.as_str());
    }
}

#[test]
#[ignore = "live providers: see native_resume_conformance_fixtures/README.md"]
fn real_host_restart_matrix() {
    assert!(env::var("SAKTI_NATIVE_LIVE").is_ok_and(|flag| flag == "1"));
    let result = Command::new("python3")
        .args(["-I", "-B"])
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/native_resume_conformance_fixtures/matrix.py"
        ))
        .status()
        .expect("python3 is required");
    assert!(result.success(), "native conformance is incomplete");
}

#[test]
#[ignore = "real shipping Host and selected provider account; local opt-in only"]
fn real_host_agent_role() {
    assert!(env::var("SAKTI_ROLE_LIVE").is_ok_and(|v| v == "1"));
    let status = Command::new("python3")
        .args(["-I", "-B"])
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/native_resume_conformance_fixtures/roles.py"
        ))
        .arg(env!("CARGO_BIN_EXE_sakti-host"))
        .status()
        .expect("python3 required");
    assert!(
        status.success(),
        "agent-role check incomplete; see typed blocker"
    );
}

#[test]
fn offline_role_preflight_distinguishes_slot_policy_and_selection() {
    let status = Command::new("python3")
        .args(["-I", "-B"])
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/native_resume_conformance_fixtures/preflight.py"
        ))
        .status()
        .expect("python3 required");
    assert!(status.success());
}
