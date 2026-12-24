//! Sequential execution: one fresh Builder session for the approved checklist.
//!
//! Sequential has no Work Slice split. The approved submission carries ordered
//! `todo` steps plus one Verify, and the launch carries exactly one `builder`
//! handoff. One durable Work Slice (`builder`) reuses the ordinary Worker
//! pipeline for the provider session, checklist, follow-ups and explicit resume.
//!
//! The first Project in the authorized Mission order anchors the Builder
//! attempt in the Worker ledger. All Projects use their Mission worktrees.
//! The Host records the already-published primary commit through the Worker
//! receipt, and Verify also requires the saved commit for each other Project.
use super::{Error, Res, selection::Selection};
use crate::lifecycle_contract::SliceDeclaration;
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::{
    LaunchOrchestration, OrchestrationMode, OrchestrationStep, OrchestrationTodo, SliceHandoff,
};
use serde_json::Value;
use std::collections::BTreeSet;

/// Reserved step identifier for the single Sequential Builder node.
pub(super) const BUILDER: &str = "builder";

/// The graph title the Mission projection shows for the Builder node.
const TITLE: &str = "Build";

/// Accept exactly one approved `builder` handoff, or reject the launch.
///
/// The protocol already reserves `builder` for Sequential: a missing, extra or
/// duplicate handoff fails before a session, worktree or checklist can exist.
pub(super) fn handoff(
    selection: &Selection,
    launch: &Value,
    references: &BTreeSet<String>,
) -> Res<SliceHandoff> {
    if selection.mode != OrchestrationMode::Seq {
        return Err(Error::Code("invalid_launch"));
    }
    let launch: LaunchOrchestration =
        serde_json::from_value(launch.clone()).map_err(|_| Error::Code("invalid_launch"))?;
    launch
        .validate(&selection.modes, OrchestrationMode::Seq, references)
        .map_err(Error::Code)?;
    let mut handoffs = launch.handoffs.into_iter();
    let handoff = handoffs.next().ok_or(Error::Code("missing_handoff"))?;
    if handoffs.next().is_some() || handoff.step_id != BUILDER {
        return Err(Error::Code("unexpected_or_duplicate_handoff"));
    }
    let seeds = checklist(selection, &handoff)?;
    // The durable checklist is the approved one, not a Leader paraphrase: the
    // approved title is the item text and every approved item stays required.
    Ok(SliceHandoff {
        todos: seeds,
        ..handoff
    })
}

/// Normalize the Builder checklist from the approved `todo` steps.
///
/// A handoff may leave `todos` empty (the Host fills them in) or echo the
/// approved checklist. It may not add, drop, reorder or downgrade an approved
/// step: an approved checklist item is always required, and its text is the
/// approved title. Optional follow-up items are added later through
/// `worker.update_todos`, so the launch itself can never rewrite the approval.
fn checklist(selection: &Selection, handoff: &SliceHandoff) -> Res<Vec<OrchestrationTodo>> {
    let approved: Vec<(&str, &str)> = selection
        .modes
        .steps(OrchestrationMode::Seq)
        .iter()
        .filter_map(|step| match step {
            OrchestrationStep::Todo { id, title } => Some((id.as_str(), title.as_str())),
            _ => None,
        })
        .collect();
    if !handoff.todos.is_empty() {
        let seeded = handoff.todos.iter().map(|todo| todo.id.as_str());
        if !approved.iter().map(|(id, _)| *id).eq(seeded) {
            return Err(Error::Code("handoff_checklist_mismatch"));
        }
        if handoff.todos.iter().any(|todo| !todo.required) {
            return Err(Error::Code("handoff_checklist_required"));
        }
    }
    Ok(approved
        .into_iter()
        .map(|(id, title)| OrchestrationTodo {
            id: id.to_owned(),
            text: title.to_owned(),
            required: true,
        })
        .collect())
}

/// The single Builder slice: one Project, the approved Builder agent, no edges.
fn declaration(selection: &Selection, handoff: &SliceHandoff, project: &str) -> SliceDeclaration {
    SliceDeclaration {
        id: BUILDER.to_owned(),
        project_id: project.to_owned(),
        title: TITLE.to_owned(),
        objective: handoff.objective.clone(),
        depends_on: Vec::new(),
        worker: Some(selection.modes.seq.builder.clone()),
    }
}

/// Resolve the Builder Project and project the approved launch.
///
/// The returned handoff is persisted by the caller, which is what seeds the
/// durable checklist before the first dispatch. The caller also owns the graph
/// acceptance gate, exactly as it does for a parallel plan.
pub(super) async fn launch(
    db: &mut SqliteConnection,
    mission: &str,
    selection: &Selection,
    launch: &Value,
    references: &BTreeSet<String>,
) -> Res<(Vec<SliceDeclaration>, Vec<SliceHandoff>)> {
    let handoff = handoff(selection, launch, references)?;
    let project = project(db, mission).await?;
    let slice = declaration(selection, &handoff, &project);
    Ok((vec![slice], vec![handoff]))
}

async fn project(db: &mut SqliteConnection, mission: &str) -> Res<String> {
    sqlx::query_scalar(
        "SELECT m.project_id FROM build_members m
           JOIN build_authorizations b USING(build_id)
           JOIN mission_members p ON p.mission_id=b.mission_id AND p.project_id=m.project_id
          WHERE b.mission_id=? AND b.state='ready' AND m.state='ready'
          ORDER BY p.ordinal LIMIT 1",
    )
    .bind(mission)
    .fetch_optional(&mut *db)
    .await?
    .ok_or(Error::Code("build_not_ready"))
}

#[cfg(test)]
mod tests {
    use super::super::selection;
    use super::*;
    use reylo::sqlx::Connection as _;
    use sakti_protocol::{AgentConfiguration, OrchestrationModes};
    use serde_json::json;

    const PROJECT: &str = "33333333-3333-4333-8333-333333333333";

    fn builder() -> AgentConfiguration {
        serde_json::from_value(json!({"agent_id":"pi","model":"large","options":{}})).unwrap()
    }

    fn approved(mode: OrchestrationMode) -> Selection {
        let modes: OrchestrationModes = serde_json::from_value(json!({
            "seq": {"builder": builder(), "steps": [
                {"kind":"todo","id":"one","title":"Read"},
                {"kind":"todo","id":"two","title":"Write"},
                {"kind":"verify","id":"v","title":"Verify","depends_on":["two"],"agent":builder()}
            ]},
            "dag": {"steps": [
                {"kind":"work_slice","id":"a","title":"API","project_id":PROJECT,
                 "depends_on":[],"agent":builder()},
                {"kind":"verify","id":"v","title":"Verify","depends_on":["a"],"agent":builder()}
            ]},
            "max": {"steps": []}
        }))
        .unwrap();
        Selection {
            revision: 3,
            submission_id: "submission".into(),
            mode,
            modes,
        }
    }

    fn todo(id: &str, text: &str, required: bool) -> Value {
        json!({"id":id,"text":text,"required":required})
    }

    fn payload(todos: Vec<Value>) -> Value {
        json!({"handoffs":[{
            "step_id":"builder",
            "objective":"Build the approved CSV export",
            "reference_ids":[],
            "todos":todos,
            "acceptance_checks":["cargo test -p exports passes"]
        }]})
    }

    fn approved_checklist() -> Value {
        payload(vec![
            todo("one", "Read the existing exporter", true),
            todo("two", "Write the CSV export", true),
        ])
    }

    fn code(error: Error) -> &'static str {
        match error {
            Error::Code(code) => code,
            _ => "unexpected",
        }
    }

    #[test]
    fn accepts_one_builder_handoff_for_the_approved_checklist() {
        let selection = approved(OrchestrationMode::Seq);
        let handoff = handoff(&selection, &approved_checklist(), &BTreeSet::new()).unwrap();
        assert_eq!(handoff.step_id, BUILDER);
        // The seed is the approved checklist: approved titles, always required.
        let seeded: Value = serde_json::to_value(&handoff.todos).unwrap();
        assert_eq!(
            seeded,
            json!([
                {"id":"one","text":"Read","required":true},
                {"id":"two","text":"Write","required":true}
            ])
        );
        let graph = selection::graph(&[declaration(&selection, &handoff, PROJECT)]);
        let slices: Value = serde_json::from_str(&graph).unwrap();
        let slices = slices["slices"].as_array().unwrap();
        assert_eq!(slices.len(), 1);
        assert_eq!(slices[0]["id"], "builder");
        assert_eq!(slices[0]["project_id"], PROJECT);
        assert_eq!(slices[0]["depends_on"], json!([]));
        // The approved Builder agent is pinned, not re-derived at dispatch time.
        assert_eq!(
            slices[0]["worker"],
            serde_json::to_value(builder()).unwrap()
        );
    }

    #[test]
    fn launch_cannot_add_drop_downgrade_or_duplicate_the_approved_checklist() {
        let selection = approved(OrchestrationMode::Seq);
        let empty = BTreeSet::new();
        let one = todo("one", "Read", true);
        let two = todo("two", "Write", true);
        // An empty seed is normalized from the approved checklist instead of
        // trusting a transcript or a stale card.
        let normalized = handoff(&selection, &payload(vec![]), &empty).unwrap();
        assert_eq!(normalized.todos.len(), 2);
        assert_eq!(normalized.todos[0].text, "Read");
        let cases = [
            (payload(vec![one.clone()]), "handoff_checklist_mismatch"),
            (
                payload(vec![one.clone(), todo("three", "Invent", false)]),
                "handoff_checklist_mismatch",
            ),
            (
                payload(vec![two, one.clone()]),
                "handoff_checklist_mismatch",
            ),
            (
                payload(vec![one.clone(), todo("two", "Write", false)]),
                "handoff_checklist_required",
            ),
        ];
        for (payload, expected) in cases {
            assert_eq!(
                code(handoff(&selection, &payload, &empty).unwrap_err()),
                expected
            );
        }
        assert_eq!(
            code(handoff(&selection, &json!({"handoffs":[]}), &empty).unwrap_err()),
            "missing_handoff"
        );
        let mut duplicate = approved_checklist();
        let repeated = duplicate["handoffs"][0].clone();
        duplicate["handoffs"] = json!([repeated.clone(), repeated]);
        assert_eq!(
            code(handoff(&selection, &duplicate, &empty).unwrap_err()),
            "unexpected_or_duplicate_handoff"
        );
    }

    #[test]
    fn a_sequential_launch_is_not_a_parallel_launch() {
        let parallel = approved(OrchestrationMode::Dag);
        assert_eq!(
            code(handoff(&parallel, &approved_checklist(), &BTreeSet::new()).unwrap_err()),
            "invalid_launch"
        );
    }

    #[test]
    fn handoff_references_must_be_approved_identifiers() {
        let selection = approved(OrchestrationMode::Seq);
        let mut launch = approved_checklist();
        launch["handoffs"][0]["reference_ids"] = json!(["hidden"]);
        assert_eq!(
            code(handoff(&selection, &launch, &BTreeSet::new()).unwrap_err()),
            "invalid_handoff_reference"
        );
        let references = BTreeSet::from(["spec".to_owned()]);
        launch["handoffs"][0]["reference_ids"] = json!(["spec"]);
        assert!(handoff(&selection, &launch, &references).is_ok());
    }

    async fn members(rows: &[(&str, &str, &str)]) -> SqliteConnection {
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE build_authorizations(build_id TEXT PRIMARY KEY,mission_id TEXT,state TEXT)",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query(
            "CREATE TABLE build_members(build_id TEXT,project_id TEXT,state TEXT,
             PRIMARY KEY(build_id,project_id))",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query(
            "CREATE TABLE mission_members(mission_id TEXT,project_id TEXT,ordinal INTEGER)",
        )
        .execute(&mut db)
        .await
        .unwrap();
        for (ordinal, (build, project, state)) in rows.iter().enumerate() {
            sqlx::query("INSERT OR IGNORE INTO build_authorizations VALUES(?,'mission','ready')")
                .bind(build)
                .execute(&mut db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO build_members VALUES(?,?,?)")
                .bind(build)
                .bind(project)
                .bind(state)
                .execute(&mut db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO mission_members VALUES('mission',?,?)")
                .bind(project)
                .bind(ordinal as i64)
                .execute(&mut db)
                .await
                .unwrap();
        }
        db
    }

    #[tokio::test]
    async fn the_approved_checklist_is_seeded_before_any_builder_dispatch() {
        let mut db = members(&[("a", PROJECT, "ready")]).await;
        // `selection::record_handoffs` stores exactly this payload before the
        // graph becomes schedulable, and the Worker prompt and todo adapter seed
        // themselves from the stored handoff on first dispatch.
        sqlx::query(
            "CREATE TABLE orchestration_handoffs(build_id TEXT,step_id TEXT,payload TEXT,
             PRIMARY KEY(build_id,step_id))",
        )
        .execute(&mut db)
        .await
        .unwrap();
        let selection = approved(OrchestrationMode::Seq);
        let (_, handoffs) = super::launch(
            &mut db,
            "mission",
            &selection,
            &approved_checklist(),
            &BTreeSet::new(),
        )
        .await
        .unwrap();
        for handoff in &handoffs {
            sqlx::query("INSERT INTO orchestration_handoffs VALUES('build',?,?)")
                .bind(&handoff.step_id)
                .bind(serde_json::to_string(handoff).unwrap())
                .execute(&mut db)
                .await
                .unwrap();
        }
        let payload: String = sqlx::query_scalar(
            "SELECT payload FROM orchestration_handoffs
              WHERE build_id='build' AND step_id='builder'",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        let stored: SliceHandoff = serde_json::from_str(&payload).unwrap();
        assert_eq!(stored.todos.len(), 2);
        assert_eq!(
            serde_json::to_value(&stored.todos).unwrap(),
            json!([
                {"id":"one","text":"Read","required":true},
                {"id":"two","text":"Write","required":true}
            ])
        );
    }

    #[tokio::test]
    async fn the_builder_project_is_the_one_ready_mission_worktree() {
        let mut db = members(&[("a", PROJECT, "ready")]).await;
        let selection = approved(OrchestrationMode::Seq);
        let launch = approved_checklist();
        let (slices, handoffs) =
            super::launch(&mut db, "mission", &selection, &launch, &BTreeSet::new())
                .await
                .unwrap();
        assert_eq!(handoffs.len(), 1);
        assert_eq!(slices.len(), 1);
        assert_eq!(slices[0].id, BUILDER);
        assert_eq!(slices[0].project_id, PROJECT);

        // Not prepared yet: no Builder session may start.
        let mut pending = members(&[("a", PROJECT, "pending")]).await;
        assert_eq!(
            code(
                super::launch(
                    &mut pending,
                    "mission",
                    &selection,
                    &launch,
                    &BTreeSet::new()
                )
                .await
                .unwrap_err()
            ),
            "build_not_ready"
        );

        // Multi-Project launch keeps exactly one Builder anchored to the first
        // Project in the approved order, even when the UUIDs sort differently.
        let second = "11111111-1111-4111-8111-111111111111";
        let mut many = members(&[("a", PROJECT, "ready"), ("a", second, "ready")]).await;
        let (slices, handoffs) =
            super::launch(&mut many, "mission", &selection, &launch, &BTreeSet::new())
                .await
                .unwrap();
        assert_eq!(slices.len(), 1);
        assert_eq!(handoffs.len(), 1);
        assert_eq!(slices[0].project_id, PROJECT);
    }
}
