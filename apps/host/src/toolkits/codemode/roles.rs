#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CodemodeRole {
    Captain,
    ProjectOnboarding,
    LeaderSpecify,
    LeaderBuild,
    LeaderDone,
    BuildWorker,
    Verify,
    Assessment,
    SubagentExplore,
    SubagentGeneral,
}

pub(crate) struct RoleCapabilities {
    pub single_project: bool,
    pub commit_pinned_only: bool,
    pub allow_external_read_paths: bool,
    pub allow_read_tools: bool,
    pub allow_write_tools: bool,
    pub allow_web_fetch: bool,
    pub allow_bash: bool,
    pub allow_subagents: bool,
    pub allow_additive_native_tools: bool,
    pub default_timeout_ms: u64,
    pub max_timeout_ms: u64,
    pub hot_inline_tools: &'static [&'static str],
    pub deferred_namespaces: &'static [&'static str],
}

pub(crate) fn capabilities(role: CodemodeRole) -> RoleCapabilities {
    use CodemodeRole::*;
    let write = matches!(
        role,
        ProjectOnboarding | LeaderSpecify | LeaderBuild | BuildWorker
    );
    let bash = matches!(
        role,
        ProjectOnboarding | LeaderSpecify | LeaderBuild | BuildWorker
    );
    let web_fetch = !matches!(role, Verify | Assessment | SubagentGeneral);
    RoleCapabilities {
        single_project: matches!(role, ProjectOnboarding | BuildWorker),
        commit_pinned_only: role == Verify,
        allow_external_read_paths: !matches!(role, Verify | SubagentGeneral | Assessment),
        allow_read_tools: !matches!(role, SubagentGeneral | Assessment),
        allow_write_tools: write,
        allow_web_fetch: web_fetch,
        allow_bash: bash,
        allow_subagents: matches!(
            role,
            Captain | ProjectOnboarding | LeaderSpecify | LeaderBuild
        ),
        allow_additive_native_tools: !matches!(
            role,
            Verify | SubagentExplore | SubagentGeneral | Assessment
        ),
        default_timeout_ms: if bash { 120_000 } else { 60_000 },
        max_timeout_ms: if bash { 600_000 } else { 300_000 },
        hot_inline_tools: if write {
            &[
                "read",
                "ls",
                "find",
                "grep",
                "hashline_edit",
                "apply_patch",
                "edit",
                "write",
                "web_fetch",
            ]
        } else if matches!(role, SubagentGeneral | Assessment) {
            &[]
        } else if web_fetch {
            &["read", "ls", "find", "grep", "web_fetch"]
        } else {
            &["read", "ls", "find", "grep"]
        },
        deferred_namespaces: match role {
            SubagentGeneral | Assessment | Verify => &[],
            BuildWorker | SubagentExplore => &["codedb"],
            Captain | ProjectOnboarding => &["codedb", "project", "orchestration"],
            _ => &["codedb", "project", "mission", "orchestration"],
        },
    }
}
