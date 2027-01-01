use sakti_protocol::{LaunchOrchestration, OrchestrationMode, OrchestrationModes};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn plan() -> Value {
    let agent = json!({"agent_id":"pi","model":"wireloop/deepseek-v4.1-flash-1214","options":{}});
    let worker = json!({"id":"api","title":"Export CSV","kind":"work_slice","agent":agent,
        "project_id":"shop","depends_on":[]});
    let verify = json!({"id":"review","title":"Verify CSV export","kind":"verify","agent":agent,
        "depends_on":["api"]});
    let mut max_worker = worker.clone();
    max_worker["depends_on"] = json!(["freeze"]);
    json!({
        "seq":{"builder":agent,"steps":[
            {"id":"api","title":"Export CSV","kind":"todo"}, verify]},
        "dag":{"steps":[worker,verify]},
        "max":{"steps":[
            {"id":"freeze","title":"Freeze CSV interface","kind":"contract_freeze",
             "project_id":"shop","agent":agent,"depends_on":[],"summary":"GET /orders/export"},
            max_worker,verify]}
    })
}

fn validate(value: Value) -> Result<(), &'static str> {
    serde_json::from_value::<OrchestrationModes>(value)
        .expect("valid transport shape")
        .validate(&["shop".into()])
}

#[test]
fn all_three_plans_are_reviewable() {
    assert_eq!(validate(plan()), Ok(()));
}

#[test]
fn verifier_must_wait_for_every_slice() {
    let mut value = plan();
    value["dag"]["steps"][1]["depends_on"] = json!([]);
    assert!(validate(value).is_err());
}

#[test]
fn contract_freeze_must_precede_workers() {
    let mut value = plan();
    value["max"]["steps"][1]["depends_on"] = json!([]);
    assert!(validate(value).is_err());
}

#[test]
fn cycle_or_unknown_project_is_rejected() {
    let mut value = plan();
    value["dag"]["steps"][0]["depends_on"] = json!(["review"]);
    assert!(validate(value).is_err());
    let mut value = plan();
    value["dag"]["steps"][0]["project_id"] = json!("other-project");
    assert!(validate(value).is_err());
}

#[test]
fn launch_only_adds_handoffs_to_approved_steps() {
    let modes: OrchestrationModes = serde_json::from_value(plan()).unwrap();
    let payload = json!({"handoffs":[{
        "step_id":"api",
        "objective":"Implement the access-controlled export endpoint",
        "reference_ids":["csv-contract"],
        "todos":[{"id":"test","text":"Check cross-store access","required":true}],
        "acceptance_checks":["Only orders in the current store can be exported"]
    }]});
    let references = BTreeSet::from(["csv-contract".into()]);
    let mut launch: LaunchOrchestration = serde_json::from_value(payload).unwrap();
    assert_eq!(
        launch.validate(&modes, OrchestrationMode::Dag, &references),
        Ok(())
    );
    assert_eq!(
        launch.validate(&modes, OrchestrationMode::Seq, &references),
        Err("unexpected_or_duplicate_handoff")
    );
    assert_eq!(
        launch.validate(&modes, OrchestrationMode::Dag, &BTreeSet::new()),
        Err("invalid_handoff_reference")
    );
    launch.handoffs.push(launch.handoffs[0].clone());
    assert_eq!(
        launch.validate(&modes, OrchestrationMode::Dag, &references),
        Err("unexpected_or_duplicate_handoff")
    );
}

#[test]
fn optional_dag_and_max_require_omitted_reasons() {
    let mut seq_only = plan();
    let obj = seq_only.as_object_mut().unwrap();
    obj.remove("dag");
    obj.remove("max");
    assert_eq!(validate(seq_only.clone()), Err("omitted_reason_required"));

    seq_only["omitted_reasons"] = json!({
        "dag": "Single-file sequential change.",
        "max": "No shared contract or scaffolding."
    });
    assert_eq!(validate(seq_only.clone()), Ok(()));

    let modes: OrchestrationModes = serde_json::from_value(seq_only).unwrap();
    let launch: LaunchOrchestration = serde_json::from_value(json!({"handoffs":[]})).unwrap();
    assert_eq!(
        launch.validate(&modes, OrchestrationMode::Dag, &BTreeSet::new()),
        Err("orchestration_mode_unavailable")
    );
    assert_eq!(
        launch.validate(&modes, OrchestrationMode::Max, &BTreeSet::new()),
        Err("orchestration_mode_unavailable")
    );

    let mut bad_reason = plan();
    bad_reason["omitted_reasons"] = json!({"dag": "Present mode cannot have omitted reason."});
    assert_eq!(validate(bad_reason), Err("invalid_omitted_reason"));
}
