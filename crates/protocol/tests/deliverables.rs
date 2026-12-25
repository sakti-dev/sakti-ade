use sakti_protocol::{
    Deliverable, DeliverableValidationCode, OrchestrationModes, SpecificationContent,
    validate_deliverables,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn agent() -> Value {
    json!({"agent_id":"pi","model":"wireloop/deepseek-v4.1-flash-1214","options":{}})
}

fn sample_coverage() -> Value {
    json!({
        "seq": {
            "todo-one": ["callable-builder", "captain-migration"],
            "todo-two": ["verify-migration"],
            "todo-three": ["managed-build-migration"]
        },
        "dag": {
            "slice-api": ["callable-builder", "captain-migration"],
            "slice-verify": ["verify-migration"],
            "slice-managed": ["managed-build-migration"]
        },
        "max": {
            "freeze": ["callable-builder"],
            "slice-captain": ["captain-migration"],
            "slice-verify": ["verify-migration"],
            "slice-managed": ["managed-build-migration"]
        }
    })
}

fn plan(coverage: Option<Value>) -> Value {
    let agent = agent();
    let mut plan = json!({
        "seq": {"builder": agent, "steps": [
            {"id":"todo-one","title":"Build the builder and captain","kind":"todo"},
            {"id":"todo-two","title":"Build the verify migration","kind":"todo"},
            {"id":"todo-three","title":"Build the managed migration","kind":"todo"},
            {"id":"review","title":"Verify the integration","kind":"verify","agent":agent,
             "depends_on":["todo-three"]}
        ]},
        "dag": {"steps": [
            {"id":"slice-api","title":"Builder and captain","kind":"work_slice","project_id":"shop",
             "agent":agent,"depends_on":[]},
            {"id":"slice-verify","title":"Verify migration","kind":"work_slice","project_id":"shop",
             "agent":agent,"depends_on":["slice-api"]},
            {"id":"slice-managed","title":"Managed migration","kind":"work_slice","project_id":"shop",
             "agent":agent,"depends_on":["slice-api","slice-verify"]},
            {"id":"review","title":"Verify the integration","kind":"verify","agent":agent,
             "depends_on":["slice-api","slice-verify","slice-managed"]}
        ]},
        "max": {"steps": [
            {"id":"freeze","title":"Freeze the builder seam","kind":"contract_freeze","project_id":"shop",
             "agent":agent,"depends_on":[],"summary":"Frozen callable builder"},
            {"id":"slice-captain","title":"Captain migration","kind":"work_slice","project_id":"shop",
             "agent":agent,"depends_on":["freeze"]},
            {"id":"slice-verify","title":"Verify migration","kind":"work_slice","project_id":"shop",
             "agent":agent,"depends_on":["freeze"]},
            {"id":"slice-managed","title":"Managed migration","kind":"work_slice","project_id":"shop",
             "agent":agent,"depends_on":["freeze","slice-captain","slice-verify"]},
            {"id":"review","title":"Verify the integration","kind":"verify","agent":agent,
             "depends_on":["freeze","slice-captain","slice-verify","slice-managed"]}
        ]}
    });
    if let Some(coverage) = coverage {
        plan["coverage"] = coverage;
    }
    plan
}

fn modes(coverage: Option<Value>) -> OrchestrationModes {
    serde_json::from_value(plan(coverage)).expect("valid transport shape")
}

fn sample_deliverables() -> Vec<Deliverable> {
    serde_json::from_value(json!([
        {
            "id": "callable-builder",
            "title": "Callable production builder",
            "project_id": "shop",
            "reference_ids": ["spec-doc"]
        },
        {
            "id": "captain-migration",
            "title": "Captain migration",
            "project_id": "shop",
            "requires": ["callable-builder"]
        },
        {
            "id": "verify-migration",
            "title": "Verify migration",
            "project_id": "shop",
            "requires": ["callable-builder"]
        },
        {
            "id": "managed-build-migration",
            "title": "Managed Build migration",
            "project_id": "shop",
            "requires": ["captain-migration", "verify-migration"]
        }
    ]))
    .expect("deliverables")
}

fn projects() -> Vec<String> {
    vec!["shop".into()]
}

fn references() -> BTreeSet<String> {
    BTreeSet::from(["spec-doc".into()])
}

fn assert_code(
    result: Result<(), sakti_protocol::DeliverableValidationError>,
    code: DeliverableValidationCode,
) {
    assert_eq!(result.unwrap_err().code, code);
}

#[test]
fn legacy_records_decode_without_contract_fields() {
    let content: SpecificationContent =
        serde_json::from_value(json!({"markdown":"# Spec","projects":[]})).unwrap();
    assert_eq!(content.deliverables, None);
    assert_eq!(
        serde_json::to_value(content).unwrap().get("deliverables"),
        None
    );

    let modes = modes(None);
    assert_eq!(modes.coverage, None);
    assert_eq!(serde_json::to_value(modes).unwrap().get("coverage"), None);
}

#[test]
fn valid_contract_and_all_mode_coverage_pass() {
    let deliverables = sample_deliverables();
    assert_eq!(
        validate_deliverables(&deliverables, &projects(), &references()),
        Ok(())
    );
    let modes = modes(Some(sample_coverage()));
    assert_eq!(modes.validate(&projects()), Ok(()));
    assert_eq!(modes.validate_coverage(&deliverables), Ok(()));
}

#[test]
fn duplicate_and_unknown_deliverable_ids_are_rejected() {
    let mut deliverables = sample_deliverables();
    deliverables.push(deliverables[0].clone());
    assert_code(
        validate_deliverables(&deliverables, &projects(), &references()),
        DeliverableValidationCode::DeliverableDuplicateId,
    );

    let mut deliverables = sample_deliverables();
    deliverables[1].requires.push("ghost".into());
    let error = validate_deliverables(&deliverables, &projects(), &references()).unwrap_err();
    assert_eq!(
        error.code,
        DeliverableValidationCode::DeliverableUnknownRequires
    );
    assert_eq!(error.deliverable_id.as_deref(), Some("captain-migration"));
    assert_eq!(error.requires.as_deref(), Some("ghost"));
}

#[test]
fn cycles_unknown_references_and_wrong_projects_are_rejected() {
    let mut deliverables = sample_deliverables();
    deliverables[0]
        .requires
        .push("managed-build-migration".into());
    assert_code(
        validate_deliverables(&deliverables, &projects(), &references()),
        DeliverableValidationCode::DeliverableCycle,
    );

    let mut deliverables = sample_deliverables();
    deliverables[0].reference_ids = vec!["missing-doc".into()];
    assert_code(
        validate_deliverables(&deliverables, &projects(), &references()),
        DeliverableValidationCode::DeliverableUnknownReference,
    );

    let mut deliverables = sample_deliverables();
    deliverables[0].project_id = "other-project".into();
    assert_code(
        validate_deliverables(&deliverables, &projects(), &references()),
        DeliverableValidationCode::DeliverableWrongProject,
    );
}

#[test]
fn missing_deliverables_are_rejected() {
    assert_code(
        validate_deliverables(&[], &projects(), &references()),
        DeliverableValidationCode::DeliverablesRequired,
    );
    assert_code(
        modes(None).validate_coverage(&sample_deliverables()),
        DeliverableValidationCode::CoverageRequired,
    );
}

#[test]
fn coverage_unknown_step_and_deliverable_are_rejected() {
    let mut coverage = sample_coverage();
    coverage["seq"]["review"] = json!(["callable-builder"]);
    assert_code(
        modes(Some(coverage)).validate_coverage(&sample_deliverables()),
        DeliverableValidationCode::CoverageUnknownStep,
    );

    let mut coverage = sample_coverage();
    coverage["seq"]["todo-one"] = json!(["callable-builder", "ghost"]);
    let error = modes(Some(coverage))
        .validate_coverage(&sample_deliverables())
        .unwrap_err();
    assert_eq!(
        error.code,
        DeliverableValidationCode::CoverageUnknownDeliverable
    );
    assert_eq!(error.step_id.as_deref(), Some("todo-one"));
    assert_eq!(error.deliverable_id.as_deref(), Some("ghost"));
}

#[test]
fn empty_missing_and_duplicate_mappings_are_rejected() {
    let mut coverage = sample_coverage();
    coverage["seq"]["todo-one"] = json!([]);
    assert_code(
        modes(Some(coverage)).validate_coverage(&sample_deliverables()),
        DeliverableValidationCode::DeliverableUnassigned,
    );

    let mut coverage = sample_coverage();
    coverage["dag"]
        .as_object_mut()
        .unwrap()
        .remove("slice-verify");
    let error = modes(Some(coverage))
        .validate_coverage(&sample_deliverables())
        .unwrap_err();
    assert_eq!(error.code, DeliverableValidationCode::DeliverableUnassigned);
    assert_eq!(error.step_id.as_deref(), Some("slice-verify"));

    let mut coverage = sample_coverage();
    coverage["seq"]["todo-two"] = json!(["verify-migration", "callable-builder"]);
    let error = modes(Some(coverage))
        .validate_coverage(&sample_deliverables())
        .unwrap_err();
    assert_eq!(
        error.code,
        DeliverableValidationCode::DeliverableDuplicateAssignment
    );
    assert_eq!(error.step_id.as_deref(), Some("todo-two"));
    assert_eq!(error.deliverable_id.as_deref(), Some("callable-builder"));
}

#[test]
fn omitted_leaf_deliverable_is_unassigned() {
    let mut deliverables = sample_deliverables();
    deliverables.push(
        serde_json::from_value(json!({
            "id": "release-notes",
            "title": "Release notes",
            "project_id": "shop"
        }))
        .unwrap(),
    );
    let mut coverage = sample_coverage();
    coverage["seq"]["todo-three"] = json!(["managed-build-migration", "release-notes"]);
    coverage["max"]["slice-managed"] = json!(["managed-build-migration", "release-notes"]);
    let error = modes(Some(coverage))
        .validate_coverage(&deliverables)
        .unwrap_err();
    assert_eq!(error.code, DeliverableValidationCode::DeliverableUnassigned);
    assert_eq!(error.mode, Some(sakti_protocol::OrchestrationMode::Dag));
    assert_eq!(error.deliverable_id.as_deref(), Some("release-notes"));
}

#[test]
fn same_step_order_and_step_ancestry_establish_prerequisites() {
    let mut coverage = sample_coverage();
    coverage["seq"]["todo-one"] = json!(["captain-migration", "callable-builder"]);
    let error = modes(Some(coverage))
        .validate_coverage(&sample_deliverables())
        .unwrap_err();
    assert_eq!(
        error.code,
        DeliverableValidationCode::DeliverablePrerequisiteUnsatisfied
    );
    assert_eq!(error.mode, Some(sakti_protocol::OrchestrationMode::Seq));
    assert_eq!(error.step_id.as_deref(), Some("todo-one"));
    assert_eq!(error.deliverable_id.as_deref(), Some("captain-migration"));
    assert_eq!(error.requires.as_deref(), Some("callable-builder"));
}

#[test]
fn prerequisite_must_come_from_an_ancestor_step() {
    let mut plan = plan(Some(sample_coverage()));
    plan["dag"]["steps"][1]["depends_on"] = json!([]);
    let modes: OrchestrationModes = serde_json::from_value(plan).unwrap();
    assert_eq!(modes.validate(&projects()), Ok(()));
    let error = modes.validate_coverage(&sample_deliverables()).unwrap_err();
    assert_eq!(
        error.code,
        DeliverableValidationCode::DeliverablePrerequisiteUnsatisfied
    );
    assert_eq!(error.mode, Some(sakti_protocol::OrchestrationMode::Dag));
    assert_eq!(error.step_id.as_deref(), Some("slice-verify"));
    assert_eq!(error.deliverable_id.as_deref(), Some("verify-migration"));
    assert_eq!(error.requires.as_deref(), Some("callable-builder"));
}

#[test]
fn valid_max_plan_without_extra_concurrency_is_accepted() {
    let mut plan = plan(Some(sample_coverage()));
    plan["max"]["steps"][2]["depends_on"] = json!(["freeze", "slice-captain"]);
    let modes: OrchestrationModes = serde_json::from_value(plan).unwrap();
    assert_eq!(modes.validate(&projects()), Ok(()));
    assert_eq!(modes.validate_coverage(&sample_deliverables()), Ok(()));
}

#[test]
fn parallel_step_must_own_its_deliverables() {
    let mut plan = plan(Some(sample_coverage()));
    plan["dag"]["steps"][0]["project_id"] = json!("docs");
    let modes: OrchestrationModes = serde_json::from_value(plan).unwrap();
    let projects = vec!["shop".to_owned(), "docs".to_owned()];
    assert_eq!(modes.validate(&projects), Ok(()));
    let error = modes.validate_coverage(&sample_deliverables()).unwrap_err();
    assert_eq!(
        error.code,
        DeliverableValidationCode::DeliverableWrongProject
    );
    assert_eq!(error.mode, Some(sakti_protocol::OrchestrationMode::Dag));
    assert_eq!(error.step_id.as_deref(), Some("slice-api"));
    assert_eq!(error.deliverable_id.as_deref(), Some("callable-builder"));
}
