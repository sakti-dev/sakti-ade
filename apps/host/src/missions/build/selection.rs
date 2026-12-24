//! Approved orchestration selection: the only executable Build launch input.
//!
//! A submission is immutable review data for one exact specification revision.
//! An approval consumes one submission with one mode. Launch, prompts and
//! scheduling read that approval back instead of trusting a caller payload, so a
//! stale card, a superseded submission or a rewritten plan cannot start work.
use super::{DB, Error, INVALID, Res, id};
use crate::lifecycle_contract::{SliceDeclaration, valid_worker};
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::{
    LaunchOrchestration, OrchestrationMode, OrchestrationModes, OrchestrationStep,
    OrchestrationSubmission, SliceHandoff,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// A Builder session is not representable as a Worker slice generation yet.
pub(super) const BUILDER_PENDING: &str = "sequential_builder_pending";

/// The approved submission, mode and plan for one Mission.
#[derive(Clone)]
pub(super) struct Selection {
    pub(crate) revision: u32,
    pub(crate) submission_id: String,
    pub(crate) mode: OrchestrationMode,
    pub(crate) modes: OrchestrationModes,
}

impl Selection {
    /// Approved Worker slices in dependency order, with approved agents pinned.
    pub(crate) fn slices(
        &self,
        handoffs: &[SliceHandoff],
    ) -> Res<Vec<(SliceDeclaration, SliceHandoff)>> {
        let mut approved = BTreeSet::new();
        for handoff in handoffs {
            if !approved.insert(handoff.step_id.as_str()) {
                return Err(Error::Code("unexpected_or_duplicate_handoff"));
            }
        }
        let workers = self
            .modes
            .steps(self.mode)
            .iter()
            .filter_map(|step| match step {
                OrchestrationStep::WorkSlice {
                    id,
                    title,
                    project_id,
                    depends_on,
                    agent,
                } => Some((id, title, project_id, depends_on, agent)),
                _ => None,
            })
            .collect::<Vec<_>>();
        if workers.len() != approved.len() {
            return Err(Error::Code("missing_handoff"));
        }
        // A Contract Freeze node is a build barrier, not a Worker slice. It never
        // projects into the runtime graph because launch only succeeds after its
        // checked commit exists; an edge to it is satisfied at that point. Every
        // edge between Workers is a real implementation dependency and survives.
        let known = workers
            .iter()
            .map(|(id, ..)| id.as_str())
            .collect::<BTreeSet<&str>>();
        let freezes = self
            .modes
            .steps(self.mode)
            .iter()
            .filter_map(|step| match step {
                OrchestrationStep::ContractFreeze { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect::<BTreeSet<&str>>();
        let mut slices = Vec::with_capacity(workers.len());
        for (step_id, title, project_id, depends_on, agent) in workers {
            let handoff = handoffs
                .iter()
                .find(|handoff| &handoff.step_id == step_id)
                .ok_or(Error::Code("missing_handoff"))?
                .clone();
            let mut kept = Vec::with_capacity(depends_on.len());
            for dependency in depends_on {
                if known.contains(dependency.as_str()) {
                    kept.push(dependency.clone());
                } else if !freezes.contains(dependency.as_str()) {
                    return Err(Error::Code("invalid_launch"));
                }
            }
            slices.push((
                SliceDeclaration {
                    id: step_id.clone(),
                    project_id: project_id.clone(),
                    title: title.clone(),
                    objective: handoff.objective.clone(),
                    depends_on: kept,
                    worker: Some(agent.clone()),
                },
                handoff,
            ));
        }
        Ok(slices)
    }
}

fn mode(value: &str) -> Res<OrchestrationMode> {
    match value {
        "seq" => Ok(OrchestrationMode::Seq),
        "dag" => Ok(OrchestrationMode::Dag),
        "max" => Ok(OrchestrationMode::Max),
        _ => Err(INVALID),
    }
}

/// Both tables arrive together; a pre-orchestration database keeps the
/// pre-orchestration approval path.
pub(super) async fn installed(db: &mut SqliteConnection) -> sqlx::Result<bool> {
    sqlx::query_scalar::<_, bool>(
        "SELECT (SELECT count(*) FROM sqlite_schema WHERE type='table'
                  AND name IN ('orchestration_submissions','orchestration_approvals'))=2",
    )
    .fetch_one(&mut *db)
    .await
}

fn decode(raw: &str, submission_id: &str, revision: u32) -> Res<OrchestrationModes> {
    let submission: OrchestrationSubmission =
        serde_json::from_str(raw).map_err(|_| Error::Code("orchestration_invalid"))?;
    if submission.submission_id != submission_id
        || submission.revision != revision
        || id(&submission.source_turn_id).ok().as_ref() != Some(&submission.source_turn_id)
    {
        return Err(DB);
    }
    Ok(submission.modes)
}

/// Reject a plan that cannot be scheduled: unknown Project, unsupported agent,
/// cycle, duplicate label, a Verify that skips a leaf, or a Max Worker that
/// could start before Contract Freeze.
fn plans(modes: &OrchestrationModes, projects: &[String]) -> Res<()> {
    modes.validate(projects).map_err(|code| {
        tracing::warn!(event = "orchestration_plan_rejected", code);
        Error::Code("orchestration_invalid")
    })?;
    let agents = std::iter::once(&modes.seq.builder)
        .chain(modes.seq.steps.iter().filter_map(OrchestrationStep::agent))
        .chain(modes.dag.steps.iter().filter_map(OrchestrationStep::agent))
        .chain(modes.max.steps.iter().filter_map(OrchestrationStep::agent));
    for agent in agents {
        if !valid_worker(agent) {
            tracing::warn!(
                event = "orchestration_plan_rejected",
                code = "invalid_worker"
            );
            return Err(Error::Code("orchestration_invalid"));
        }
    }
    // One dedicated freeze commit per Project. Two freeze steps for one Project
    // could never both be the single commit a Worker branches from.
    let mut frozen = BTreeSet::new();
    for step in &modes.max.steps {
        if let OrchestrationStep::ContractFreeze { project_id, .. } = step
            && !frozen.insert(project_id.as_str())
        {
            tracing::warn!(
                event = "orchestration_plan_rejected",
                code = "duplicate_contract_freeze"
            );
            return Err(Error::Code("orchestration_invalid"));
        }
    }
    Ok(())
}

async fn projects(c: &mut SqliteConnection, mission: &str) -> Res<Vec<String>> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT project_id FROM mission_members WHERE mission_id=? ORDER BY ordinal",
    )
    .bind(mission)
    .fetch_all(&mut *c)
    .await?;
    if !(1..=8).contains(&ids.len()) || ids.iter().any(|v| id(v).ok().as_ref() != Some(v)) {
        return Err(DB);
    }
    Ok(ids)
}

const SUBMISSION: &str = "SELECT payload,submission_id FROM orchestration_submissions
     WHERE mission_id=? AND revision=? ORDER BY rowid DESC LIMIT 1";
const SUBMISSION_EXISTS: &str =
    "SELECT EXISTS(SELECT 1 FROM orchestration_submissions WHERE mission_id=? AND revision=?)";

/// True when a reviewable submission waits on approval for this exact revision.
pub(super) async fn pending(c: &mut SqliteConnection, mission: &str, revision: u32) -> Res<bool> {
    if !installed(c).await? {
        return Ok(false);
    }
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM orchestration_submissions WHERE mission_id=? AND revision=?)",
    )
    .bind(mission)
    .bind(revision)
    .fetch_one(&mut *c)
    .await?)
}

/// Consume one submission for the exact revision the user reviewed.
///
/// `Ok(None)` means this Mission has no orchestration submission for the
/// revision, so the pre-orchestration approval contract still applies.
pub(super) async fn require(
    c: &mut SqliteConnection,
    mission: &str,
    revision: u32,
    requested: Option<(&str, &str)>,
    known: &[String],
) -> Res<Option<Selection>> {
    if !installed(c).await? {
        return match requested {
            // The tables that would prove this selection are absent. Refuse rather
            // than accept an unverifiable claim that later reads would ignore.
            Some(_) => Err(Error::Code("orchestration_not_installed")),
            None => Ok(None),
        };
    }
    let Some((want_submission, want_mode)) = requested else {
        let exists: bool = sqlx::query_scalar(SUBMISSION_EXISTS)
            .bind(mission)
            .bind(revision)
            .fetch_one(&mut *c)
            .await?;
        return if exists {
            Err(Error::Code("orchestration_selection_required"))
        } else {
            Ok(None)
        };
    };
    // Resubmission supersedes an unconsumed plan for the same revision.
    let pending: Option<(String, String)> = sqlx::query_as(SUBMISSION)
        .bind(mission)
        .bind(revision)
        .fetch_optional(&mut *c)
        .await?;
    let Some((payload, latest)) = pending.filter(|(_, latest)| latest == want_submission) else {
        return Err(Error::Code("orchestration_selection_stale"));
    };
    let selected = mode(want_mode)?;
    let modes = decode(&payload, &latest, revision)?;
    plans(&modes, known)?;
    Ok(Some(Selection {
        revision,
        submission_id: want_submission.to_owned(),
        mode: selected,
        modes,
    }))
}

const APPROVED: &str = "SELECT a.submission_id,a.revision,a.mode,s.payload
     FROM orchestration_approvals a
     JOIN orchestration_submissions s USING(mission_id,submission_id,revision)
     WHERE a.mission_id=?";
const GATE: &str =
    "SELECT spec_revision,approved_revision FROM mission_delivery_gate WHERE mission_id=?";

/// The approval a Build is executing under, cross-checked against the gate.
pub(super) async fn approved(c: &mut SqliteConnection, mission: &str) -> Res<Option<Selection>> {
    if !installed(c).await? {
        return Ok(None);
    }
    let row: Option<(String, u32, String, String)> = sqlx::query_as(APPROVED)
        .bind(mission)
        .fetch_optional(&mut *c)
        .await?;
    let Some((submission_id, revision, stored_mode, payload)) = row else {
        return Ok(None);
    };
    let gate: Option<(u32, Option<u32>)> = sqlx::query_as(GATE)
        .bind(mission)
        .fetch_optional(&mut *c)
        .await?;
    if gate != Some((revision, Some(revision))) {
        return Err(Error::Code("orchestration_selection_stale"));
    }
    let selected = mode(&stored_mode)?;
    let modes = decode(&payload, &submission_id, revision)?;
    plans(&modes, &projects(c, mission).await?)?;
    Ok(Some(Selection {
        revision,
        submission_id,
        mode: selected,
        modes,
    }))
}

/// Approved reference identifiers for one revision.
pub(super) async fn references(
    c: &mut SqliteConnection,
    mission: &str,
    revision: u32,
) -> Res<BTreeSet<String>> {
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='specify_revision_references')",
    )
    .fetch_one(&mut *c)
    .await?
    {
        return Ok(BTreeSet::new());
    }
    Ok(sqlx::query_scalar(
        "SELECT reference_id FROM specify_revision_references
          WHERE mission_id=? AND revision=? ORDER BY ordinal",
    )
    .bind(mission)
    .bind(revision)
    .fetch_all(&mut *c)
    .await?
    .into_iter()
    .collect())
}

/// Validate a launch against the approved selection and project its graph.
///
/// Every identifier, Project, agent and edge comes from the approval. The launch
/// contributes only per-Worker detail that the approval left open.
pub(super) fn launch(
    selection: &Selection,
    launch: &Value,
    references: &BTreeSet<String>,
) -> Res<(Vec<SliceDeclaration>, Vec<SliceHandoff>)> {
    if selection.mode == OrchestrationMode::Seq {
        // One fresh Builder session replaces the Worker slice scheduler.
        return Err(Error::Code(BUILDER_PENDING));
    }
    let launch: LaunchOrchestration =
        serde_json::from_value(launch.clone()).map_err(|_| Error::Code("invalid_launch"))?;
    launch
        .validate(&selection.modes, selection.mode, references)
        .map_err(Error::Code)?;
    let projected = selection.slices(&launch.handoffs)?;
    Ok((
        projected.iter().map(|(slice, _)| slice.clone()).collect(),
        projected.into_iter().map(|(_, handoff)| handoff).collect(),
    ))
}

/// Persist the accepted handoffs so a restart, a Verify repair or a Worker
/// replacement reads the same instructions the approval authorized.
pub(super) async fn record_handoffs(
    c: &mut SqliteConnection,
    build: &str,
    handoffs: &[SliceHandoff],
) -> sqlx::Result<()> {
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='orchestration_handoffs')",
    )
    .fetch_one(&mut *c)
    .await?
    {
        return Ok(());
    }
    for handoff in handoffs {
        sqlx::query(
            "INSERT INTO orchestration_handoffs(build_id,step_id,payload) VALUES(?,?,?)
             ON CONFLICT(build_id,step_id) DO UPDATE SET payload=excluded.payload",
        )
        .bind(build)
        .bind(&handoff.step_id)
        .bind(serde_json::to_string(handoff).map_err(|error| sqlx::Error::Encode(Box::new(error)))?)
        .execute(&mut *c)
        .await?;
    }
    Ok(())
}

/// Canonical persisted graph for accepted Worker slices.
pub(super) fn graph(slices: &[SliceDeclaration]) -> String {
    json!({ "slices": slices }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sakti_protocol::OrchestrationMode;

    const API: &str = "33333333-3333-4333-8333-333333333333";

    fn agent() -> Value {
        json!({"agent_id":"pi","model":"large","options":{}})
    }

    fn modes() -> OrchestrationModes {
        serde_json::from_value(json!({
            "seq": {"builder": agent(), "steps": [
                {"kind":"todo","id":"one","title":"Read"},
                {"kind":"todo","id":"two","title":"Write"},
                {"kind":"verify","id":"v","title":"Verify","depends_on":["two"],"agent":agent()}
            ]},
            "dag": {"steps": [
                {"kind":"work_slice","id":"a","title":"API","project_id":API,
                 "depends_on":[],"agent":agent()},
                {"kind":"work_slice","id":"b","title":"Checks","project_id":API,
                 "depends_on":["a"],"agent":agent()},
                {"kind":"verify","id":"v","title":"Verify","depends_on":["a","b"],"agent":agent()}
            ]},
            "max": {"steps": [
                {"kind":"contract_freeze","id":"f","title":"Freeze","project_id":API,
                 "depends_on":[],"agent":agent(),"summary":"Publish the shared schema"},
                {"kind":"work_slice","id":"a","title":"API","project_id":API,
                 "depends_on":["f"],"agent":agent()},
                {"kind":"work_slice","id":"b","title":"Checks","project_id":API,
                 "depends_on":["f"],"agent":agent()},
                {"kind":"verify","id":"v","title":"Verify","depends_on":["f","a","b"],"agent":agent()}
            ]}
        }))
        .unwrap()
    }

    fn selection(mode: OrchestrationMode) -> Selection {
        Selection {
            revision: 3,
            submission_id: "submission".into(),
            mode,
            modes: modes(),
        }
    }

    fn handoff(step: &str) -> Value {
        json!({"step_id":step,"objective":"Do the work","reference_ids":[],
               "todos":[],"acceptance_checks":["cargo test"]})
    }

    fn payload(steps: &[&str]) -> Value {
        json!({"handoffs": steps.iter().map(|step| handoff(step)).collect::<Vec<_>>()})
    }

    fn code(result: Res<(Vec<SliceDeclaration>, Vec<SliceHandoff>)>) -> &'static str {
        match result {
            Err(Error::Code(code)) => code,
            Err(other) => panic!("unexpected error: {other:?}"),
            Ok(_) => panic!("expected a rejection"),
        }
    }

    #[test]
    fn dag_launch_projects_the_approved_plan_not_the_payload() {
        let references = BTreeSet::new();
        let (slices, handoffs) = launch(
            &selection(OrchestrationMode::Dag),
            &payload(&["b", "a"]),
            &references,
        )
        .unwrap();
        assert_eq!(slices.len(), 2);
        assert_eq!(handoffs.len(), 2);
        assert_eq!(slices[0].id, "a");
        assert_eq!(slices[0].project_id, API);
        assert_eq!(slices[0].title, "API");
        assert_eq!(slices[0].objective, "Do the work");
        assert!(slices[0].depends_on.is_empty());
        assert_eq!(slices[0].worker.as_ref().unwrap().agent_id, "pi");
        assert_eq!(
            slices[0].worker.as_ref().unwrap().model.as_deref(),
            Some("large")
        );
        assert_eq!(slices[1].id, "b");
        assert_eq!(slices[1].depends_on, vec!["a".to_owned()]);
    }

    #[test]
    fn handoffs_must_match_the_approved_worker_steps_exactly_once() {
        let references = BTreeSet::new();
        let dag = || selection(OrchestrationMode::Dag);
        assert_eq!(
            code(launch(&dag(), &payload(&["a"]), &references)),
            "missing_handoff"
        );
        assert_eq!(
            code(launch(&dag(), &payload(&["a", "b", "a"]), &references)),
            "unexpected_or_duplicate_handoff"
        );
        assert_eq!(
            code(launch(&dag(), &payload(&["a", "b", "v"]), &references)),
            "unexpected_or_duplicate_handoff"
        );
        // A legacy launch shape cannot bypass authorization.
        assert_eq!(
            code(launch(
                &dag(),
                &json!({"mode":"dag","slices":[]}),
                &references
            )),
            "invalid_launch"
        );
    }

    #[test]
    fn handoff_references_must_be_approved_identifiers() {
        let mut payload = payload(&["a", "b"]);
        payload["handoffs"][0]["reference_ids"] = json!(["missing"]);
        assert_eq!(
            code(launch(
                &selection(OrchestrationMode::Dag),
                &payload,
                &BTreeSet::new()
            )),
            "invalid_handoff_reference"
        );
        payload["handoffs"][0]["reference_ids"] = json!(["spec"]);
        let references = BTreeSet::from(["spec".to_owned()]);
        assert!(launch(&selection(OrchestrationMode::Dag), &payload, &references).is_ok());
    }

    #[test]
    fn sequential_waits_for_its_builder_session() {
        let references = BTreeSet::new();
        assert_eq!(
            code(launch(
                &selection(OrchestrationMode::Seq),
                &payload(&["builder"]),
                &references
            )),
            BUILDER_PENDING
        );
        assert_eq!(BUILDER_PENDING, "sequential_builder_pending");
    }

    #[test]
    fn max_projects_every_worker_edge_but_the_freeze_barrier() {
        // The freeze commit is checked before launch, so its node is not a
        // runtime slice; a Worker-to-Worker dependency must still be kept.
        let mut modes = modes();
        for step in &mut modes.max.steps {
            if let OrchestrationStep::WorkSlice { id, depends_on, .. } = step
                && id.as_str() == "b"
            {
                depends_on.push("a".to_owned());
            }
        }
        let selection = Selection {
            revision: 3,
            submission_id: "submission".into(),
            mode: OrchestrationMode::Max,
            modes,
        };
        let (slices, _) = launch(&selection, &payload(&["a", "b"]), &BTreeSet::new()).unwrap();
        assert_eq!(slices.len(), 2);
        assert!(slices[0].depends_on.is_empty());
        assert_eq!(slices[1].depends_on, vec!["a".to_owned()]);
    }

    #[test]
    fn a_dependency_outside_the_approved_plan_is_rejected() {
        let mut modes = modes();
        for step in &mut modes.max.steps {
            if let OrchestrationStep::WorkSlice { id, depends_on, .. } = step
                && id.as_str() == "a"
            {
                depends_on.push("unknown".to_owned());
            }
        }
        let selection = Selection {
            revision: 3,
            submission_id: "submission".into(),
            mode: OrchestrationMode::Max,
            modes,
        };
        assert_eq!(
            code(launch(&selection, &payload(&["a", "b"]), &BTreeSet::new())),
            "invalid_launch"
        );
    }

    #[test]
    fn a_stored_plan_must_be_schedulable_for_the_mission_projects() {
        let projects = vec![API.to_owned()];
        assert!(plans(&modes(), &projects).is_ok());
        assert!(plans(&modes(), &[]).is_err());
        let mut unknown = modes();
        unknown.dag.steps[0] = serde_json::from_value(json!({
            "kind":"work_slice","id":"a","title":"API",
            "project_id":"44444444-4444-4444-8444-444444444444",
            "depends_on":[],"agent":agent()
        }))
        .unwrap();
        assert!(plans(&unknown, &projects).is_err());
    }
}
