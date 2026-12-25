//! Sakti tool descriptions, examples, and Code Mode guidance.

/// Description, usage guidance, and example from one tool's Markdown file.
pub struct ToolCopy {
    pub summary: &'static str,
    pub usage: &'static str,
    pub example: &'static str,
}

impl ToolCopy {
    const fn from_markdown(markdown: &'static str) -> Self {
        let (summary, rest) = split_paragraph(markdown);
        let (usage, example) = split_paragraph(rest);
        Self {
            summary,
            usage,
            example,
        }
    }
}

const fn split_paragraph(markdown: &str) -> (&str, &str) {
    let bytes = markdown.as_bytes();
    let mut offset = 0;
    while offset + 1 < bytes.len() {
        if bytes[offset] == b'\n' && bytes[offset + 1] == b'\n' {
            let (paragraph, rest) = markdown.split_at(offset);
            let (_, rest) = rest.split_at(2);
            return (paragraph, rest);
        }
        offset += 1;
    }
    panic!("tool Markdown must contain a description, usage guidance, and an example");
}

pub const PROVIDER_LIST_GUIDE: &str = include_str!("../../prompts/tools/provider-list.md");
pub const PROVIDER_LIST: ToolCopy = ToolCopy::from_markdown(PROVIDER_LIST_GUIDE);

pub const NO_SAKTI_TOOLS: &str = include_str!("../../prompts/tools/no-sakti-tools.md");
pub const SKILLS_REQUIRED: &str = include_str!("../../prompts/tools/skills-required.md");

pub mod assessment {
    pub const MERGE: &str = include_str!("../../prompts/tools/assessment/merge.md");
    pub const RESULT_RULE: &str = include_str!("../../prompts/tools/assessment/result-rule.md");
    pub const WORKER_RECOVERY: &str =
        include_str!("../../prompts/tools/assessment/worker-recovery.md");
}

pub mod captain {
    use super::ToolCopy;

    pub const FALLBACK_RULE: &str = include_str!("../../prompts/tools/captain/fallback-rule.md");
    pub const MISSION_GET: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/captain/mission-get.md"));
    pub const MISSION_LIST: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/captain/mission-list.md"));
    pub const MISSION_PROPOSE: ToolCopy = ToolCopy::from_markdown(include_str!(
        "../../prompts/tools/captain/mission-propose.md"
    ));
    pub const PROJECT_CLONE: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/captain/project-clone.md"));
    pub const PROJECT_INIT: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/captain/project-init.md"));
    pub const PROJECT_LIST: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/captain/project-list.md"));
    pub const PROJECT_OPEN: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/captain/project-open.md"));
    pub const PROJECT_REGISTER: ToolCopy = ToolCopy::from_markdown(include_str!(
        "../../prompts/tools/captain/project-register.md"
    ));
    pub const SKILL_LIST: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/captain/skill-list.md"));
    pub const SKILL_READ: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/captain/skill-read.md"));
    pub const SUBAGENT_RUN: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/captain/subagent-run.md"));
}

pub mod codedb {
    pub const CALLERS: &str = include_str!("../../prompts/tools/codedb/callers.md");
    pub const CALLPATH: &str = include_str!("../../prompts/tools/codedb/callpath.md");
    pub const CONTEXT: &str = include_str!("../../prompts/tools/codedb/context.md");
    pub const DISCOVERY_GUIDE: &str = include_str!("../../prompts/tools/codedb/discovery-guide.md");
    pub const EXPLAIN: &str = include_str!("../../prompts/tools/codedb/explain.md");
    pub const LIST_DIR: &str = include_str!("../../prompts/tools/codedb/list_dir.md");
    pub const LOCAL_INDEX_RULE: &str =
        include_str!("../../prompts/tools/codedb/local-index-rule.md");
    pub const NAMESPACE_DESCRIPTION: &str =
        include_str!("../../prompts/tools/codedb/namespace-description.md");
    pub const NAMESPACE_GUIDE: &str = include_str!("../../prompts/tools/codedb/namespace-guide.md");
    pub const OUTLINE: &str = include_str!("../../prompts/tools/codedb/outline.md");
    pub const READ: &str = include_str!("../../prompts/tools/codedb/read.md");
    pub const SEARCH: &str = include_str!("../../prompts/tools/codedb/search.md");
    pub const STATUS: &str = include_str!("../../prompts/tools/codedb/status.md");
    pub const SYMBOL: &str = include_str!("../../prompts/tools/codedb/symbol.md");
}

pub mod codemode {
    pub const DESCRIPTION: &str = include_str!("../../prompts/tools/codemode/description.md");
    pub const BASH_OUTPUT_FILTER: &str =
        include_str!("../../prompts/tools/codemode/bash-output-filter.md");
    pub const FILE_DISCOVERY_FALLBACK: &str =
        include_str!("../../prompts/tools/codemode/file-discovery-fallback.md");
    pub const MCP_RESULT_GUIDE: &str =
        include_str!("../../prompts/tools/codemode/mcp-result-guide.md");

    /// Project selector already encoded as a JavaScript string literal by the Host.
    pub enum DiscoveryExample<'a> {
        CatalogOnly,
        CodeDb { project: Option<&'a str> },
    }

    /// The live catalog and guidance shown to an agent for one turn.
    pub struct TurnGuide<'a> {
        pub transport: &'a str,
        pub playbook: &'a str,
        pub discovery: DiscoveryExample<'a>,
        pub file_pair: bool,
        pub declarations: &'a str,
        pub rules: &'a str,
        pub namespaces: &'a str,
        pub deferred_namespaces: &'a str,
    }

    pub fn turn_guide(guide: TurnGuide<'_>) -> String {
        // Both samples are complete async bodies. api() is available even with
        // no project or domain bindings; never illustrate a tool that is absent.
        let (single, multiple) = match guide.discovery {
            DiscoveryExample::CatalogOnly => (
                "return text(await api());".into(),
                r#"return text("Available functions:", await api());"#.into(),
            ),
            DiscoveryExample::CodeDb { project } => {
                let selector = project
                    .map(|id| format!("project: {id}, "))
                    .unwrap_or_default();
                let call = format!(
                    "await codedb.context({{{selector}task: 'Where does the Host register HTTP routes? Return the relevant file and symbol.', max_tokens: 2500}})"
                );
                let multiple = if guide.file_pair {
                    format!(
                        r#"return text(await read({{{selector}path: "AGENTS.md"}}), await ls({{{selector}path: "."}}));"#
                    )
                } else {
                    format!("return text(\"Code discovery:\", {call});")
                };
                (format!("return text({call});"), multiple)
            }
        };
        format!(
            include_str!("../../prompts/tools/codemode/turn-guide.md"),
            guide.declarations,
            guide.namespaces,
            guide.deferred_namespaces,
            transport = guide.transport,
            playbook = guide.playbook,
            single = single,
            multiple = multiple,
            rules = guide.rules,
        )
    }

    pub mod playbooks {
        pub const ASSESSMENT: &str =
            include_str!("../../prompts/tools/codemode/playbooks/assessment.md");
        pub const BUILD: &str = include_str!("../../prompts/tools/codemode/playbooks/build.md");
        pub const CAPTAIN: &str = include_str!("../../prompts/tools/codemode/playbooks/captain.md");
        pub const DONE: &str = include_str!("../../prompts/tools/codemode/playbooks/done.md");
        pub const EXPLORE: &str = include_str!("../../prompts/tools/codemode/playbooks/explore.md");
        pub const GENERAL: &str = include_str!("../../prompts/tools/codemode/playbooks/general.md");
        pub const ONBOARDING: &str =
            include_str!("../../prompts/tools/codemode/playbooks/onboarding.md");
        pub const SPECIFY: &str = include_str!("../../prompts/tools/codemode/playbooks/specify.md");
        pub const VERIFY: &str = include_str!("../../prompts/tools/codemode/playbooks/verify.md");
        pub const WORKER: &str = include_str!("../../prompts/tools/codemode/playbooks/worker.md");
    }
}

pub mod leader {
    pub const BUILD_RETRY_PREPARATION: &str =
        include_str!("../../prompts/tools/leader/build-retry_preparation.md");
    pub const ORCHESTRATION_LAUNCH: &str = concat!(
        include_str!("../../prompts/tools/leader/orchestration-launch.md"),
        "\n",
        include_str!("../../prompts/skills/orchestration/handoff.md")
    );
    pub const ORCHESTRATION_STATUS: &str =
        include_str!("../../prompts/tools/leader/orchestration-status.md");
    pub const PHASE_BINDINGS: &str = include_str!("../../prompts/tools/leader/phase-bindings.md");
    pub const SKILL_LIST: &str = include_str!("../../prompts/tools/leader/skill-list.md");
    pub const SKILL_READ: &str = include_str!("../../prompts/tools/leader/skill-read.md");
    pub const SPECIFY_PROPOSE: &str = include_str!("../../prompts/tools/leader/specify-propose.md");
    pub const SPECIFY_SUBMIT: &str = concat!(
        include_str!("../../prompts/tools/leader/specify-submit.md"),
        "\n",
        include_str!("../../prompts/skills/orchestration/planning.md")
    );
    pub const SUBAGENT_RUN: &str = include_str!("../../prompts/tools/leader/subagent-run.md");
    pub const WORK_SLICE_MANAGE: &str =
        include_str!("../../prompts/tools/leader/work_slice-manage.md");
    pub const WORK_SLICE_PROPOSE_REWORK: &str =
        include_str!("../../prompts/tools/leader/work_slice-propose_rework.md");
    pub const WORK_SLICE_REPORT_SCOPE_HOLD: &str =
        include_str!("../../prompts/tools/leader/work_slice-report_scope_hold.md");
    pub const WORKER_MESSAGE: &str = include_str!("../../prompts/tools/leader/worker-message.md");
}

pub mod onboarding {
    use super::ToolCopy;

    pub const ONBOARDING_COMMIT_EXISTING_CHANGES: ToolCopy = ToolCopy::from_markdown(include_str!(
        "../../prompts/tools/onboarding/onboarding-commit_existing_changes.md"
    ));
    pub const ONBOARDING_MAIN_STATUS: ToolCopy = ToolCopy::from_markdown(include_str!(
        "../../prompts/tools/onboarding/onboarding-main_status.md"
    ));
    pub const ONBOARDING_READY: ToolCopy = ToolCopy::from_markdown(include_str!(
        "../../prompts/tools/onboarding/onboarding-ready.md"
    ));
    pub const SKILL_LIST: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/onboarding/skill-list.md"));
    pub const SKILL_READ: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/onboarding/skill-read.md"));
    pub const SUBAGENT_RUN: ToolCopy = ToolCopy::from_markdown(include_str!(
        "../../prompts/tools/onboarding/subagent-run.md"
    ));
}

pub mod verify {
    use super::ToolCopy;

    pub const CODEMODE_POLICY: &str = include_str!("../../prompts/tools/verify/codemode-policy.md");
    pub const EVIDENCE_ONLY: &str = include_str!("../../prompts/tools/verify/evidence-only.md");
    pub const SKILL_LIST: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/verify/skill-list.md"));
    pub const SKILL_READ: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/verify/skill-read.md"));
    pub const SNAPSHOT_READER: &str = include_str!("../../prompts/tools/verify/snapshot-reader.md");
    pub const VERDICT_POLICY: &str = include_str!("../../prompts/tools/verify/verdict-policy.md");
    pub const VERIFY_COMMIT: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/verify/verify-commit.md"));
    pub const VERIFY_DIFF: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/verify/verify-diff.md"));
    pub const VERIFY_SUBMIT_VERDICT: ToolCopy = ToolCopy::from_markdown(include_str!(
        "../../prompts/tools/verify/verify-submit_verdict.md"
    ));
}

pub mod worker {
    pub const OBSERVE_LIST: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/worker/worker-list.md"));
    pub const OBSERVE_STATUS: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/worker/worker-status.md"));
    pub const OBSERVE_READ: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/worker/worker-read.md"));
    use super::ToolCopy;

    pub const CODEMODE_POLICY: &str = include_str!("../../prompts/tools/worker/codemode-policy.md");
    pub const SELECTION_SCHEMA: &str =
        include_str!("../../prompts/tools/worker/selection-schema.md");
    pub const SKILL_LIST: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/worker/skill-list.md"));
    pub const SKILL_READ: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/worker/skill-read.md"));
    pub const WORKER_COMPLETE: ToolCopy = ToolCopy::from_markdown(include_str!(
        "../../prompts/tools/worker/worker-complete.md"
    ));
    pub const WORKER_MESSAGE_LEADER: ToolCopy = ToolCopy::from_markdown(include_str!(
        "../../prompts/tools/worker/worker-message_leader.md"
    ));
    pub const WORKER_UPDATE_TODOS: ToolCopy = ToolCopy::from_markdown(include_str!(
        "../../prompts/tools/worker/worker-update_todos.md"
    ));
}

pub mod workspace {
    use super::ToolCopy;

    pub const APPLY_PATCH: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/workspace/apply_patch.md"));
    pub const BASH: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/workspace/bash.md"));
    pub const EDIT: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/workspace/edit.md"));
    pub const FIND: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/workspace/find.md"));
    pub const GREP: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/workspace/grep.md"));
    pub const HASHLINE_EDIT: ToolCopy = ToolCopy::from_markdown(include_str!(
        "../../prompts/tools/workspace/hashline_edit.md"
    ));
    pub const LS: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/workspace/ls.md"));
    pub const READ: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/workspace/read.md"));
    pub const SCRIPT_MANAGE: ToolCopy = ToolCopy::from_markdown(include_str!(
        "../../prompts/tools/workspace/script-manage.md"
    ));
    pub const WEB_FETCH: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/workspace/web_fetch.md"));
    pub const WRITE: ToolCopy =
        ToolCopy::from_markdown(include_str!("../../prompts/tools/workspace/write.md"));
}
