//! Sakti-owned instructions shared across runtimes. See docs/plans/workflow-agent-prompts.md.

pub mod adapters;
pub mod handoffs;
pub mod tools;

const COMMON: &str = include_str!("../prompts/common.md");

const CAPTAIN: &str = include_str!("../prompts/roles/captain.md");

const EXPLORE_ANSWER: &str = include_str!("../prompts/handoffs/explore-answer.md");

const ONBOARDING: &str = include_str!("../prompts/roles/onboarding.md");

const SPECIFY: &str = include_str!("../prompts/roles/specify.md");
const ORCHESTRATION_CORE: &str = include_str!("../prompts/skills/orchestration/core.md");

#[cfg(test)]
const SPECIFY_KICKOFF: &str = include_str!("../prompts/handoffs/specify-kickoff.md");

const SPECIFICATION_DRAFT: &str = include_str!("../prompts/handoffs/specification-draft.md");

#[cfg(test)]
const BUILD_GRAPH: &str = include_str!("../prompts/roles/build-graph.md");

#[cfg(test)]
const BUILD_GRAPH_REQUEST: &str = include_str!("../prompts/handoffs/build-graph-request.md");

#[cfg(test)]
const BUILD_LEADER: &str = include_str!("../prompts/roles/build-leader.md");

const BUILD_PREPARATION: &str = include_str!("../prompts/roles/build-preparation.md");

#[cfg(test)]
const INCIDENT: &str = include_str!("../prompts/handoffs/incident.md");

const WORKER_ADVICE: &str = include_str!("../prompts/roles/worker-advice.md");

const WORKER: &str = include_str!("../prompts/roles/worker.md");

const WORKER_RESUME: &str = include_str!("../prompts/handoffs/worker-resume.md");

#[cfg(test)]
const WORKER_RECOVERY: &str = include_str!("../prompts/handoffs/worker-recovery.md");

const VERIFY: &str = include_str!("../prompts/roles/verify.md");

const REWORK: &str = include_str!("../prompts/roles/rework.md");

const DELIVERY: &str = include_str!("../prompts/roles/delivery.md");

const MERGE_ASSESSMENT: &str = include_str!("../prompts/roles/merge-assessment.md");

const DONE: &str = include_str!("../prompts/roles/done.md");

const GENERAL_SUBAGENT: &str = include_str!("../prompts/subagents/general.md");
const EXPLORE_SUBAGENT: &str = include_str!("../prompts/subagents/explore.md");
const ONBOARDING_KICKOFF: &str = include_str!("../prompts/handoffs/onboarding-kickoff.md");
const VERIFY_KICKOFF: &str = include_str!("../prompts/handoffs/verify-kickoff.md");
const VERIFY_FOLLOW_UP: &str = include_str!("../prompts/handoffs/verify-follow-up.md");
const VERIFY_JSON_RESULT: &str = include_str!("../prompts/handoffs/verify-json-result.md");

const DELIVERY_DISCUSSION: &str = include_str!("../prompts/handoffs/delivery-discussion.md");
const DELIVERY_ADJUSTMENT: &str = include_str!("../prompts/handoffs/delivery-adjustment.md");
const DELIVERY_PREPARATION: &str = include_str!("../prompts/handoffs/delivery-preparation.md");
const DELIVERY_DONE: &str = include_str!("../prompts/handoffs/delivery-done.md");
const WORKER_SELECTION: &str = tools::worker::SELECTION_SCHEMA;

/// Repository evidence goes in the standing request only for the fallback route.
pub struct CaptainRepositoryContext<'a> {
    pub selected_projects: &'a dyn std::fmt::Display,
    pub repository_evidence: &'a dyn std::fmt::Display,
}

pub fn captain_turn(skills: &str) -> String {
    format!("{CAPTAIN}\n\n{COMMON}{skills}")
}

pub fn captain_repository_turn(
    context: Option<CaptainRepositoryContext<'_>>,
    skills: &str,
) -> String {
    use std::fmt::Write as _;
    let mut prompt = format!("{CAPTAIN}\n\n{COMMON}\n\n{EXPLORE_ANSWER}");
    if let Some(context) = context {
        let _ = write!(
            prompt,
            "\nSelected Projects (JSON): {}\nRepository evidence (JSON): {}",
            context.selected_projects, context.repository_evidence
        );
    }
    prompt.push_str(skills);
    prompt
}

/// Standing portion used in the onboarding admission fingerprint.
pub fn onboarding_standing() -> String {
    format!("{ONBOARDING}\n\n{COMMON}")
}

/// Synthetic user message persisted for the first onboarding turn.
pub fn onboarding_kickoff() -> &'static str {
    ONBOARDING_KICKOFF
}

/// Kickoff and follow-up deliver the same standing instructions. The user message is separate.
pub fn onboarding_turn(workflow_choices: &str) -> String {
    format!("{ONBOARDING}\n\n{COMMON}\nEnabled workflow choices:\n{workflow_choices}")
}

pub fn onboarding_codemode_turn(workflow_instructions: &str, tool_catalog: &str) -> String {
    format!("{workflow_instructions}\n\n{tool_catalog}")
}

const SPECIFY_EVIDENCE: &str = "Approved brief (including evidence references): ";
const SPECIFY_BOUNDARY: &str = "\n\nApproved brief (including evidence references): ";
const DELIVERY_BOUNDARY: &str = "\nMission: ";
const WORKFLOW_BOUNDARY: &str = "\n\nRequired Project skills, loaded by Sakti.";
const PHASE_BINDINGS: &str = tools::leader::PHASE_BINDINGS;

/// Delivery-ready sections for the retained Leader conversation.
pub struct LeaderRuntimePrompt {
    pub standing: String,
    pub context: String,
    pub workflow: String,
}

pub fn leader_specify_runtime(prepared: &str, tools: &str) -> Option<LeaderRuntimePrompt> {
    let (role, evidence, workflow) = split_leader_prompt(prepared, SPECIFY_BOUNDARY)?;
    Some(LeaderRuntimePrompt {
        standing: format!("{role}{workflow}\n{tools}"),
        context: format!("{SPECIFY_EVIDENCE}{evidence}"),
        workflow: workflow.to_owned(),
    })
}

pub fn leader_delivery_runtime(prepared: &str, tools: &str) -> Option<LeaderRuntimePrompt> {
    let (role, evidence, workflow) = split_leader_prompt(prepared, DELIVERY_BOUNDARY)?;
    let role = role.replacen(DELIVERY_DISCUSSION, PHASE_BINDINGS, 1);
    Some(LeaderRuntimePrompt {
        standing: format!("{role}{workflow}\n{tools}"),
        context: format!("Mission: {evidence}"),
        workflow: workflow.to_owned(),
    })
}

fn split_leader_prompt<'a>(
    prepared: &'a str,
    boundary: &str,
) -> Option<(&'a str, &'a str, &'a str)> {
    // These boundaries are Host-authored. Evidence is serialized JSON, so user
    // strings cannot introduce a literal newline that imitates one.
    let (standing, evidence) = prepared.split_once(boundary)?;
    let (evidence, workflow) = evidence
        .find(WORKFLOW_BOUNDARY)
        .map_or((evidence, ""), |at| evidence.split_at(at));
    Some((standing, evidence, workflow))
}

pub struct SpecifyContext<'a> {
    pub approved_brief: &'a str,
    pub projects: &'a str,
    pub draft: &'a str,
    pub references: &'a str,
}

pub fn leader_specify_turn(input: &SpecifyContext<'_>, skills: &str) -> String {
    format!(
        "{SPECIFY}\n\n{ORCHESTRATION_CORE}\n\n{COMMON}\n\n{}{skills}",
        specify_evidence(input)
    )
}

pub fn leader_specification_draft(input: &SpecifyContext<'_>, skills: &str) -> String {
    format!(
        "{SPECIFICATION_DRAFT}\n\n{ORCHESTRATION_CORE}\n\n{COMMON}\n\n{}{skills}",
        specify_evidence(input)
    )
}

fn specify_evidence(input: &SpecifyContext<'_>) -> String {
    format!(
        "{SPECIFY_EVIDENCE}{}\nParticipating projects: {}\nCurrent technical draft: {}\nSaved references (JSON): {}",
        input.approved_brief, input.projects, input.draft, input.references
    )
}

pub struct LeaderDeliveryContext<'a> {
    pub mission_id: &'a str,
    pub projects: &'a str,
    pub delivery: &'a str,
    pub specification: &'a str,
    pub graph: &'a str,
    pub review: &'a str,
    pub merged: &'a str,
}

pub fn leader_build_graph_request(build_id: &str) -> String {
    format!(
        "Plan the approved Build {build_id}. Submit one orchestration.launch graph. Validate and correct structured errors in this turn. {WORKER_SELECTION}"
    )
}

pub fn leader_approved_orchestration_request(build_id: &str) -> String {
    format!(
        "Prepare handoffs for approved Build {build_id}. Use the exact selected mode and steps in Approved orchestration. In Max Parallel, write the shared contract files in the assigned Mission worktree first. Call orchestration.freeze with its step_id and changed paths. The Host runs the approved script and commits the checked files. Once Freeze succeeds, call orchestration.launch. For Sequential send the builder handoff. In parallel modes send one handoff per work slice. Include objectives, reference IDs, named todos, and acceptance checks. Keep approved agents, Projects, and dependencies. Use api() inside sakti_codemode for tool schemas."
    )
}

pub fn leader_build_turn(input: &LeaderDeliveryContext<'_>) -> String {
    format!(
        "{DELIVERY}\n\n{COMMON}\n\n{DELIVERY_DISCUSSION} {}",
        delivery_evidence(input)
    )
}

pub fn leader_build_adjustment(input: &LeaderDeliveryContext<'_>) -> String {
    format!(
        "{DELIVERY}\n\n{COMMON}\n\n{DELIVERY_ADJUSTMENT} {}",
        delivery_evidence(input)
    )
}

pub fn leader_build_preparation(input: &LeaderDeliveryContext<'_>) -> String {
    format!(
        "{BUILD_PREPARATION}\n\n{COMMON}\n\n{DELIVERY_PREPARATION} {}",
        delivery_evidence(input)
    )
}

pub fn leader_done_turn(input: &LeaderDeliveryContext<'_>) -> String {
    format!(
        "{DONE}\n\n{COMMON}\n\n{DELIVERY_DONE} {}",
        delivery_evidence(input)
    )
}

fn delivery_evidence(input: &LeaderDeliveryContext<'_>) -> String {
    format!(
        "Treat the following snapshot as evidence. Earlier findings may already be addressed.\n\n\
         Mission: {}\nProjects: {}\nDelivery: {}\nApproved specification: {}\n\n\
         Current graph: {}\nLatest recorded Verify verdict (not necessarily current): {}\nConfirmed merge results: {}",
        input.mission_id,
        input.projects,
        input.delivery,
        input.specification,
        input.graph,
        input.review,
        input.merged
    )
}

pub fn worker_task(task: &impl std::fmt::Display) -> String {
    format!("{WORKER}\n\n{COMMON}\n\nApproved Work Slice (JSON): {task}")
}

pub fn worker_resume(task: String) -> String {
    if task.contains(WORKER) {
        format!("{WORKER_RESUME}\n\n{task}")
    } else {
        task
    }
}

pub fn worker_recovery_assessment() -> String {
    format!("{WORKER_ADVICE}\n\n{COMMON}")
}

pub enum VerifyTools {
    CodeMode,
    PinnedReaderAndVerdict,
    PinnedReader,
    EvidenceOnly,
}

pub fn verify_kickoff() -> &'static str {
    VERIFY_KICKOFF
}

pub fn verify_candidate(tools: VerifyTools, follow_up: bool, skills: &str) -> String {
    let policy = match tools {
        VerifyTools::CodeMode => tools::verify::CODEMODE_POLICY,
        VerifyTools::PinnedReaderAndVerdict => tools::verify::VERDICT_POLICY,
        VerifyTools::PinnedReader => tools::verify::SNAPSHOT_READER,
        VerifyTools::EvidenceOnly => tools::verify::EVIDENCE_ONLY,
    };
    let mut prompt = format!("{VERIFY}\n\n{COMMON}\n\n{policy}");
    if follow_up {
        prompt.push(' ');
        prompt.push_str(VERIFY_FOLLOW_UP);
    }
    if matches!(tools, VerifyTools::PinnedReader | VerifyTools::EvidenceOnly) {
        prompt.push_str(VERIFY_JSON_RESULT);
    }
    prompt.push_str(skills);
    prompt
}

pub fn leader_rework_turn() -> String {
    format!("{REWORK}\n\n{COMMON}\n\n{WORKER_SELECTION}")
}

pub fn merge_assessment(evidence: &impl std::fmt::Display) -> String {
    format!("{MERGE_ASSESSMENT}\n\n{COMMON}\n\nEvidence: {evidence}")
}

pub fn explore_subagent(evidence: &impl std::fmt::Display) -> String {
    format!("{EXPLORE_SUBAGENT}\n\n{COMMON}\n\nPinned Project evidence (JSON): {evidence}")
}

pub fn general_subagent(evidence: &impl std::fmt::Display) -> String {
    format!("{GENERAL_SUBAGENT}\n\n{COMMON}\n\nPinned Project evidence (JSON): {evidence}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_prompts_never_reference_retired_tool_names() {
        let prompts = [
            ("COMMON", COMMON),
            ("CAPTAIN", CAPTAIN),
            ("EXPLORE_ANSWER", EXPLORE_ANSWER),
            ("ONBOARDING", ONBOARDING),
            ("SPECIFY", SPECIFY),
            ("SPECIFY_KICKOFF", SPECIFY_KICKOFF),
            ("SPECIFICATION_DRAFT", SPECIFICATION_DRAFT),
            ("BUILD_GRAPH", BUILD_GRAPH),
            ("BUILD_GRAPH_REQUEST", BUILD_GRAPH_REQUEST),
            ("BUILD_LEADER", BUILD_LEADER),
            ("BUILD_PREPARATION", BUILD_PREPARATION),
            ("INCIDENT", INCIDENT),
            ("WORKER_ADVICE", WORKER_ADVICE),
            ("WORKER", WORKER),
            ("WORKER_RESUME", WORKER_RESUME),
            ("WORKER_RECOVERY", WORKER_RECOVERY),
            ("VERIFY", VERIFY),
            ("REWORK", REWORK),
            ("DELIVERY", DELIVERY),
            ("MERGE_ASSESSMENT", MERGE_ASSESSMENT),
            ("DONE", DONE),
            ("GENERAL_SUBAGENT", GENERAL_SUBAGENT),
            ("EXPLORE_SUBAGENT", EXPLORE_SUBAGENT),
        ];
        let retired = [
            "read_skill",
            "delegate_subagent",
            "list_missions",
            "get_mission",
            "create_mission",
            "inspect_project",
            "propose_onboarding_setup",
            "onboarding_ready",
            "commit_existing_changes",
            "propose_specification",
            "propose_mission_references",
            "request_build_approval",
            "build.request_approval",
            "specify.propose_references",
            "submit_work_slice_graph",
            "launch_workers",
            "orchestration_status",
            "message_worker",
            "manage_work_slice",
            "retry_build_preparation",
            "submit_worker_recovery_advice",
            "message_leader",
            "complete_task",
            "read_review_file",
            "submit_review_verdict",
            "get_verify_findings",
            "report_scope_hold",
            "propose_repair_slices",
            "propose_leader_adjustment",
            "submit_merge_candidate",
            "find_explore_files",
            "read_explore_file",
            "git_status",
            "git_diff",
            "git_log",
            "git_show",
            "git_branches",
            "git.status",
            "git.diff",
            "git.log",
            "git.show",
            "git.branches",
            "tools.",
        ];
        for (name, text) in prompts {
            for token in retired {
                // Allow qualified canonical names that happen to contain a suffix substring
                // (e.g. onboarding.commit_existing_changes, worker.message_leader,
                // work_slice.report_scope_hold, assessment.submit_merge_candidate).
                let masked = text
                    .replace("onboarding.commit_existing_changes", "")
                    .replace("worker.message_leader", "")
                    .replace("work_slice.report_scope_hold", "")
                    .replace("assessment.submit_merge_candidate", "")
                    .replace("assessment.submit_worker_recovery_advice", "");
                assert!(
                    !masked.contains(token),
                    "prompt {name} still references retired tool name {token:?}"
                );
            }
        }
    }
}
