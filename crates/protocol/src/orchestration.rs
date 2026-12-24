use crate::AgentConfiguration;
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
    pub dag: ParallelPlan,
    pub max: ParallelPlan,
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
    pub fn steps(&self, mode: OrchestrationMode) -> &[OrchestrationStep] {
        match mode {
            OrchestrationMode::Seq => &self.seq.steps,
            OrchestrationMode::Dag => &self.dag.steps,
            OrchestrationMode::Max => &self.max.steps,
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
        validate_parallel(&self.dag.steps, projects, false)?;
        validate_parallel(&self.max.steps, projects, true)
    }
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
