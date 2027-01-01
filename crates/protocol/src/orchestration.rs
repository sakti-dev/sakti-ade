use crate::AgentConfiguration;
use crate::specify::{Deliverable, DeliverableValidationCode, DeliverableValidationError};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrchestrationMode {
    Seq,
    Dag,
    Max,
}

impl OrchestrationMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Seq => "seq",
            Self::Dag => "dag",
            Self::Max => "max",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubmitOrchestration {
    pub revision: u32,
    pub modes: OrchestrationModes,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrchestrationSubmission {
    pub submission_id: String,
    pub revision: u32,
    pub modes: OrchestrationModes,
    pub source_turn_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApproveOrchestration {
    pub request_id: String,
    pub revision: u32,
    pub submission_id: String,
    pub mode: OrchestrationMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchOrchestration {
    pub handoffs: Vec<SliceHandoff>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SliceHandoff {
    pub step_id: String,
    pub objective: String,
    pub reference_ids: Vec<String>,
    pub todos: Vec<OrchestrationTodo>,
    pub acceptance_checks: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owned_paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrchestrationTodo {
    pub id: String,
    pub text: String,
    pub required: bool,
}

impl LaunchOrchestration {
    pub fn validate(
        &self,
        modes: &OrchestrationModes,
        mode: OrchestrationMode,
        references: &BTreeSet<String>,
    ) -> Result<(), &'static str> {
        if !modes.has_mode(mode) {
            return Err("orchestration_mode_unavailable");
        }
        let mut expected: BTreeSet<_> = if mode == OrchestrationMode::Seq {
            BTreeSet::from(["builder"])
        } else {
            modes
                .steps(mode)
                .iter()
                .filter_map(|step| match step {
                    OrchestrationStep::WorkSlice { id, .. } => Some(id.as_str()),
                    _ => None,
                })
                .collect()
        };
        for handoff in &self.handoffs {
            if !expected.remove(handoff.step_id.as_str()) {
                return Err("unexpected_or_duplicate_handoff");
            }
            handoff.validate(references)?;
        }
        if !expected.is_empty() {
            return Err("missing_handoff");
        }
        Ok(())
    }
}

impl SliceHandoff {
    fn validate(&self, references: &BTreeSet<String>) -> Result<(), &'static str> {
        let mut checks = BTreeSet::new();
        if !bounded(&self.objective, 2048)
            || !(1..=16).contains(&self.acceptance_checks.len())
            || self
                .acceptance_checks
                .iter()
                .any(|check| !bounded(check, 1024) || !checks.insert(check))
            || self.owned_paths.len() > 32
            || self.owned_paths.iter().any(|path| {
                !bounded(path, 1024)
                    || path.contains(['\\', '\0'])
                    || path.split('/').any(|part| matches!(part, "" | "." | ".."))
            })
        {
            return Err("invalid_handoff");
        }
        let mut seen = BTreeSet::new();
        if self
            .reference_ids
            .iter()
            .any(|id| !references.contains(id) || !seen.insert(id))
        {
            return Err("invalid_handoff_reference");
        }
        let mut todos = BTreeSet::new();
        if self.todos.len() > 32
            || self.todos.iter().any(|todo| {
                !bounded(&todo.id, 64)
                    || !todos.insert(todo.id.as_str())
                    || !bounded(&todo.text, 256)
            })
        {
            return Err("invalid_handoff_todos");
        }
        Ok(())
    }
}

fn bounded(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrchestrationModes {
    pub seq: SequentialPlan,
    /// Optional DAG plan; omitted when sequential execution is strictly required or trivial.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dag: Option<ParallelPlan>,
    /// Optional Max Parallel plan; omitted when no shared freeze/scaffolding unlocks parallel Workers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<ParallelPlan>,
    /// Explicit justification for each omitted optional mode (`"dag"` and/or `"max"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted_reasons: Option<BTreeMap<String, String>>,
    /// Deliverable coverage for each mode; omitted on legacy submissions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<OrchestrationCoverage>,
}

/// Build step IDs mapped to their ordered deliverable IDs in each mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrchestrationCoverage {
    /// Sequential todo IDs to delivered result IDs.
    pub seq: BTreeMap<String, Vec<String>>,
    /// DAG Work Slice IDs to delivered result IDs; present iff `modes.dag` is present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dag: Option<BTreeMap<String, Vec<String>>>,
    /// Max Parallel Work Slice and Contract Freeze IDs to delivered result IDs; present iff `modes.max` is present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<BTreeMap<String, Vec<String>>>,
}

impl OrchestrationCoverage {
    fn for_mode(&self, mode: OrchestrationMode) -> Option<&BTreeMap<String, Vec<String>>> {
        match mode {
            OrchestrationMode::Seq => Some(&self.seq),
            OrchestrationMode::Dag => self.dag.as_ref(),
            OrchestrationMode::Max => self.max.as_ref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SequentialPlan {
    pub builder: AgentConfiguration,
    pub steps: Vec<OrchestrationStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParallelPlan {
    pub steps: Vec<OrchestrationStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OrchestrationStep {
    Todo {
        id: String,
        title: String,
    },
    WorkSlice {
        id: String,
        title: String,
        project_id: String,
        depends_on: Vec<String>,
        agent: AgentConfiguration,
    },
    ContractFreeze {
        id: String,
        title: String,
        project_id: String,
        depends_on: Vec<String>,
        agent: AgentConfiguration,
        summary: String,
    },
    Verify {
        id: String,
        title: String,
        depends_on: Vec<String>,
        agent: AgentConfiguration,
    },
}

impl OrchestrationStep {
    pub fn id(&self) -> &str {
        self.labels().0
    }

    fn labels(&self) -> (&str, &str) {
        match self {
            Self::Todo { id, title }
            | Self::WorkSlice { id, title, .. }
            | Self::ContractFreeze { id, title, .. }
            | Self::Verify { id, title, .. } => (id, title),
        }
    }

    pub fn depends_on(&self) -> &[String] {
        match self {
            Self::Todo { .. } => &[],
            Self::WorkSlice { depends_on, .. }
            | Self::ContractFreeze { depends_on, .. }
            | Self::Verify { depends_on, .. } => depends_on,
        }
    }

    pub fn agent(&self) -> Option<&AgentConfiguration> {
        match self {
            Self::Todo { .. } => None,
            Self::WorkSlice { agent, .. }
            | Self::ContractFreeze { agent, .. }
            | Self::Verify { agent, .. } => Some(agent),
        }
    }
}

impl OrchestrationModes {
    pub fn has_mode(&self, mode: OrchestrationMode) -> bool {
        match mode {
            OrchestrationMode::Seq => true,
            OrchestrationMode::Dag => self.dag.is_some(),
            OrchestrationMode::Max => self.max.is_some(),
        }
    }

    pub fn steps(&self, mode: OrchestrationMode) -> &[OrchestrationStep] {
        match mode {
            OrchestrationMode::Seq => &self.seq.steps,
            OrchestrationMode::Dag => self.dag.as_ref().map_or(&[], |plan| plan.steps.as_slice()),
            OrchestrationMode::Max => self.max.as_ref().map_or(&[], |plan| plan.steps.as_slice()),
        }
    }

    pub fn validate(&self, projects: &[String]) -> Result<(), &'static str> {
        let Some((verify, todos)) = self.seq.steps.split_last() else {
            return Err("sequential_steps_required");
        };
        validate_labels(&self.seq.steps)?;
        if !(1..=32).contains(&todos.len())
            || !todos.iter().all(|step| {
                matches!(step, OrchestrationStep::Todo { .. }) && step.id() != "builder"
            })
            || !matches!(verify, OrchestrationStep::Verify { .. })
        {
            return Err("invalid_sequential_steps");
        }
        // The UI projects the ordered checklist into a single Builder node.
        if verify.id() == "builder"
            || (!verify.depends_on().is_empty()
                && verify.depends_on() != [todos.last().unwrap().id()]
                && verify.depends_on() != ["builder"])
        {
            return Err("invalid_sequential_verify");
        }
        if let Some(dag) = &self.dag {
            validate_parallel(&dag.steps, projects, false)?;
        }
        if let Some(max) = &self.max {
            validate_parallel(&max.steps, projects, true)?;
        }
        if let Some(reasons) = &self.omitted_reasons {
            for (key, value) in reasons {
                let omitted = match key.as_str() {
                    "dag" => self.dag.is_none(),
                    "max" => self.max.is_none(),
                    _ => return Err("invalid_omitted_reason"),
                };
                if !omitted || !bounded(value, 512) {
                    return Err("invalid_omitted_reason");
                }
            }
        }
        for (key, present) in [("dag", self.dag.is_some()), ("max", self.max.is_some())] {
            if !present
                && !self
                    .omitted_reasons
                    .as_ref()
                    .and_then(|reasons| reasons.get(key))
                    .is_some_and(|reason| bounded(reason, 512))
            {
                return Err("omitted_reason_required");
            }
        }
        Ok(())
    }

    /// Validate each mode's Build step mapping against the saved deliverables.
    pub fn validate_coverage(
        &self,
        deliverables: &[Deliverable],
    ) -> Result<(), DeliverableValidationError> {
        let Some(coverage) = &self.coverage else {
            return Err(DeliverableValidationError::new(
                DeliverableValidationCode::CoverageRequired,
            ));
        };
        if deliverables.is_empty() {
            return Err(DeliverableValidationError::new(
                DeliverableValidationCode::DeliverablesRequired,
            ));
        }
        for mode in [
            OrchestrationMode::Seq,
            OrchestrationMode::Dag,
            OrchestrationMode::Max,
        ] {
            match (self.has_mode(mode), coverage.for_mode(mode)) {
                (true, Some(map)) => {
                    validate_mode_coverage(mode, self.steps(mode), map, deliverables)?;
                }
                (true, None) => {
                    return Err(DeliverableValidationError::new(
                        DeliverableValidationCode::CoverageRequired,
                    )
                    .mode(mode));
                }
                (false, Some(_)) => {
                    return Err(DeliverableValidationError::new(
                        DeliverableValidationCode::CoverageUnknownStep,
                    )
                    .mode(mode));
                }
                (false, None) => {}
            }
        }
        Ok(())
    }
}

fn validate_mode_coverage(
    mode: OrchestrationMode,
    steps: &[OrchestrationStep],
    coverage: &BTreeMap<String, Vec<String>>,
    deliverables: &[Deliverable],
) -> Result<(), DeliverableValidationError> {
    let expected = build_steps(mode, steps);
    let expected_ids: BTreeSet<&str> = expected.iter().map(|(id, _)| *id).collect();
    for step_id in coverage.keys() {
        if !expected_ids.contains(step_id.as_str()) {
            return Err(DeliverableValidationError::new(
                DeliverableValidationCode::CoverageUnknownStep,
            )
            .mode(mode)
            .step(step_id));
        }
    }
    for &(step_id, _) in &expected {
        if coverage.get(step_id).is_none_or(Vec::is_empty) {
            return Err(DeliverableValidationError::new(
                DeliverableValidationCode::DeliverableUnassigned,
            )
            .mode(mode)
            .step(step_id));
        }
    }

    let by_id: BTreeMap<&str, &Deliverable> = deliverables
        .iter()
        .map(|deliverable| (deliverable.id.as_str(), deliverable))
        .collect();
    let mut assigned = BTreeSet::new();
    for &(step_id, project_id) in &expected {
        for deliverable_id in &coverage[step_id] {
            let Some(deliverable) = by_id.get(deliverable_id.as_str()) else {
                return Err(DeliverableValidationError::new(
                    DeliverableValidationCode::CoverageUnknownDeliverable,
                )
                .mode(mode)
                .step(step_id)
                .deliverable(deliverable_id));
            };
            if !assigned.insert(deliverable.id.as_str()) {
                return Err(DeliverableValidationError::new(
                    DeliverableValidationCode::DeliverableDuplicateAssignment,
                )
                .mode(mode)
                .step(step_id)
                .deliverable(&deliverable.id));
            }
            if project_id.is_some_and(|project| project != deliverable.project_id.as_str()) {
                return Err(DeliverableValidationError::new(
                    DeliverableValidationCode::DeliverableWrongProject,
                )
                .mode(mode)
                .step(step_id)
                .deliverable(&deliverable.id));
            }
        }
    }

    let ancestors = step_ancestors(mode, steps);
    for &(step_id, _) in &expected {
        let mut available: BTreeSet<&str> = ancestors
            .get(step_id)
            .into_iter()
            .flatten()
            .filter_map(|ancestor| coverage.get(*ancestor))
            .flatten()
            .map(String::as_str)
            .collect();
        for deliverable_id in &coverage[step_id] {
            let deliverable = by_id[deliverable_id.as_str()];
            if let Some(requires) = deliverable
                .requires
                .iter()
                .find(|requires| !available.contains(requires.as_str()))
            {
                return Err(DeliverableValidationError::new(
                    DeliverableValidationCode::DeliverablePrerequisiteUnsatisfied,
                )
                .mode(mode)
                .step(step_id)
                .deliverable(&deliverable.id)
                .requires(requires));
            }
            available.insert(deliverable.id.as_str());
        }
    }

    for deliverable in deliverables {
        if !assigned.contains(deliverable.id.as_str()) {
            return Err(DeliverableValidationError::new(
                DeliverableValidationCode::DeliverableUnassigned,
            )
            .mode(mode)
            .deliverable(&deliverable.id));
        }
    }
    Ok(())
}

fn build_steps(mode: OrchestrationMode, steps: &[OrchestrationStep]) -> Vec<(&str, Option<&str>)> {
    steps
        .iter()
        .filter_map(|step| match (mode, step) {
            (_, OrchestrationStep::Verify { .. }) => None,
            (OrchestrationMode::Seq, _) => Some((step.id(), None)),
            (
                _,
                OrchestrationStep::WorkSlice { project_id, .. }
                | OrchestrationStep::ContractFreeze { project_id, .. },
            ) => Some((step.id(), Some(project_id.as_str()))),
            _ => None,
        })
        .collect()
}

fn step_ancestors<'a>(
    mode: OrchestrationMode,
    steps: &'a [OrchestrationStep],
) -> BTreeMap<&'a str, BTreeSet<&'a str>> {
    let mut ancestors = BTreeMap::new();
    if mode == OrchestrationMode::Seq {
        for (index, step) in steps.iter().enumerate() {
            ancestors.insert(
                step.id(),
                steps[..index].iter().map(|step| step.id()).collect(),
            );
        }
        return ancestors;
    }
    let dependencies: BTreeMap<&str, BTreeSet<&str>> = steps
        .iter()
        .map(|step| {
            (
                step.id(),
                step.depends_on().iter().map(String::as_str).collect(),
            )
        })
        .collect();
    let mut visiting = BTreeSet::new();
    for step in steps {
        collect_ancestors(step.id(), &dependencies, &mut ancestors, &mut visiting);
    }
    ancestors
}

fn collect_ancestors<'a>(
    id: &'a str,
    dependencies: &BTreeMap<&'a str, BTreeSet<&'a str>>,
    memo: &mut BTreeMap<&'a str, BTreeSet<&'a str>>,
    visiting: &mut BTreeSet<&'a str>,
) -> BTreeSet<&'a str> {
    if let Some(ancestors) = memo.get(id) {
        return ancestors.clone();
    }
    if !visiting.insert(id) {
        return BTreeSet::new();
    }
    let mut ancestors = BTreeSet::new();
    if let Some(prerequisites) = dependencies.get(id) {
        for &prerequisite in prerequisites {
            if !dependencies.contains_key(prerequisite) {
                continue;
            }
            ancestors.insert(prerequisite);
            ancestors.extend(collect_ancestors(
                prerequisite,
                dependencies,
                memo,
                visiting,
            ));
        }
    }
    visiting.remove(id);
    memo.insert(id, ancestors.clone());
    ancestors
}

fn validate_labels(steps: &[OrchestrationStep]) -> Result<(), &'static str> {
    let mut ids = BTreeSet::new();
    for step in steps {
        let (id, title) = step.labels();
        if id.is_empty()
            || id.len() > 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            || !ids.insert(id)
            || title.trim().is_empty()
            || title.len() > 128
        {
            return Err("invalid_or_duplicate_step");
        }
    }
    Ok(())
}

fn validate_parallel(
    steps: &[OrchestrationStep],
    projects: &[String],
    max: bool,
) -> Result<(), &'static str> {
    validate_labels(steps)?;
    let workers = steps
        .iter()
        .filter(|step| matches!(step, OrchestrationStep::WorkSlice { .. }))
        .count();
    let verifies: Vec<_> = steps
        .iter()
        .filter(|step| matches!(step, OrchestrationStep::Verify { .. }))
        .collect();
    let freezes: BTreeSet<_> = steps
        .iter()
        .filter_map(|step| match step {
            OrchestrationStep::ContractFreeze { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    if !(1..=64).contains(&workers)
        || verifies.len() != 1
        || (max && (freezes.is_empty() || freezes.len() > projects.len()))
        || (!max && !freezes.is_empty())
    {
        return Err("invalid_parallel_steps");
    }
    let mut graph = BTreeMap::new();
    for step in steps {
        let dependencies = step.depends_on();
        let unique: BTreeSet<_> = dependencies.iter().map(String::as_str).collect();
        if unique.len() != dependencies.len() || unique.len() > 32 {
            return Err("invalid_dependencies");
        }
        match step {
            OrchestrationStep::Todo { .. } => return Err("invalid_parallel_step_kind"),
            OrchestrationStep::WorkSlice { project_id, .. }
            | OrchestrationStep::ContractFreeze { project_id, .. }
                if !projects.contains(project_id) =>
            {
                return Err("unknown_orchestration_project");
            }
            OrchestrationStep::ContractFreeze { summary, .. }
                if summary.trim().is_empty()
                    || summary.len() > 1024
                    || !dependencies.is_empty() =>
            {
                return Err("invalid_contract_freeze");
            }
            _ => {}
        }
        graph.insert(step.id(), unique);
    }
    let mut ancestors: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    while !graph.is_empty() {
        let Some((&id, _)) = graph.iter().find(|(_, prerequisites)| {
            prerequisites
                .iter()
                .all(|dependency| ancestors.contains_key(dependency))
        }) else {
            return Err("cycle_or_unknown_dependency");
        };
        let mut inherited = BTreeSet::new();
        for previous in graph.remove(id).unwrap() {
            inherited.insert(previous);
            inherited.extend(ancestors[previous].iter().copied());
        }
        ancestors.insert(id, inherited);
    }

    let verifier = verifies[0].id();
    if ancestors[verifier].len() != steps.len() - 1 {
        return Err("verify_must_follow_every_step");
    }
    if max
        && steps.iter().any(|step| {
            matches!(step, OrchestrationStep::WorkSlice { .. })
                && !freezes.is_subset(&ancestors[step.id()])
        })
    {
        return Err("worker_must_follow_contract_freeze");
    }
    Ok(())
}
