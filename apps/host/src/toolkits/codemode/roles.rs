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
    let bash = matches!(role, LeaderBuild | BuildWorker);
    RoleCapabilities {
        single_project: matches!(role, ProjectOnboarding | BuildWorker),
        commit_pinned_only: role == Verify,
        allow_external_read_paths: !matches!(role, Verify | SubagentGeneral | Assessment),
        allow_read_tools: !matches!(role, SubagentGeneral | Assessment),
        allow_write_tools: write,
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
            &["read", "ls", "find", "grep", "edit", "write", "move", "rm"]
        } else if matches!(role, SubagentGeneral | Assessment) {
            &[]
        } else {
            &["read", "ls", "find", "grep"]
        },
        deferred_namespaces: match role {
            SubagentGeneral | Assessment => &[],
            Verify => &["git"],
            BuildWorker | SubagentExplore => &["codedb", "git"],
            Captain | ProjectOnboarding => &["codedb", "git", "project", "orchestration"],
            _ => &["codedb", "git", "project", "mission", "orchestration"],
        },
    }
}
