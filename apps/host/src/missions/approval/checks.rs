use super::{Code, INVALID, LARGE, Res};
use sakti_protocol::{
    AgentSelection, LeaderAttempt, LeaderAttemptStatus, PlanTurnErrorCode, ProposalInput,
};
use std::{
    collections::HashSet,
    env,
    path::Path,
    process::{Output, Stdio},
    time::Duration,
};
use tokio::process::Command;
use uuid::{Uuid, Variant};

pub(super) fn id(value: &str) -> Res<()> {
    let id = Uuid::parse_str(value).map_err(|_| INVALID)?;
    if id.get_version_num() != 4 || id.get_variant() != Variant::RFC4122 || id.to_string() != value
    {
        return Err(INVALID);
    }
    Ok(())
}

fn text(value: &str, limit: usize, single_line: bool) -> Res<()> {
    if value.len() > limit {
        return Err(LARGE);
    }
    if value.trim().is_empty() || (single_line && value.chars().any(char::is_control)) {
        return Err(INVALID);
    }
    Ok(())
}

pub(super) fn selection(s: &AgentSelection) -> Res<()> {
    let a = &s.configuration;
    if a.options.len() > 32 {
        return Err(INVALID);
    }
    if a.agent_id.len() > 64 {
        return Err(LARGE);
    }
    if !a
        .agent_id
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_lowercase())
        || !a
            .agent_id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(INVALID);
    }
    if let Some(p) = &s.profile_id {
        id(p)?;
    }
    if let Some(m) = &a.model {
        text(m, 256, true)?;
    }
    for (k, v) in &a.options {
        text(k, 64, true)?;
        if v.len() > 256 {
            return Err(LARGE);
        }
    }
    Ok(())
}

pub(super) fn input(input: &ProposalInput) -> Res<()> {
    // Structured ACP output uses the same budget as an HTTP submission.
    if serde_json::to_vec(input).map_err(|_| INVALID)?.len() > 64 * 1024 {
        return Err(LARGE);
    }
    let b = &input.brief;
    if serde_json::to_vec(b).map_err(|_| INVALID)?.len() > 32 * 1024 {
        return Err(LARGE);
    }
    text(&b.title, 128, true)?;
    text(&b.objective, 8192, false)?;
    if b.constraints.len() > 32
        || b.acceptance_criteria.len() > 32
        || b.exploration_ids.len() > 32
        || b.explore_worker_ids.len() > 8
        || input.projects.len() > 8
    {
        return Err(INVALID);
    }
    if b.acceptance_criteria.is_empty() || input.projects.is_empty() {
        return Err(INVALID);
    }
    for line in b.constraints.iter().chain(&b.acceptance_criteria) {
        text(line, 2048, false)?;
    }
    let mut seen = HashSet::new();
    for e in &b.exploration_ids {
        id(e)?;
        if !seen.insert(e) {
            return Err(INVALID);
        }
    }
    seen.clear();
    for worker in &b.explore_worker_ids {
        id(worker)?;
        if !seen.insert(worker) {
            return Err(INVALID);
        }
    }
    seen.clear();
    for p in &input.projects {
        id(&p.project_id)?;
        if !seen.insert(&p.project_id) {
            return Err(INVALID);
        }
        if !p.base_branch.starts_with("refs/heads/")
            || p.base_branch.len() == "refs/heads/".len()
            || p.base_branch.contains('\0')
        {
            return Err(INVALID);
        }
    }
    if let Some(s) = &input.leader_selection {
        selection(s)?;
    }
    Ok(())
}

async fn git(root: &Path, args: &[&str]) -> Res<Output> {
    // Never use a checkout-relative executable or inherit Git overrides, helpers or hooks.
    let exe = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .map(|p| p.join("git"))
        .find(|p| p.is_file())
        .ok_or(Code("project_unavailable"))?;
    let mut cmd = Command::new(exe);
    cmd.env_clear()
        .env("LC_ALL", "C")
        .env("PATH", "/dev/null")
        .env("GIT_EXEC_PATH", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "--no-pager",
            "--no-lazy-fetch",
            "--no-replace-objects",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-C",
        ])
        .arg(root)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    tokio::time::timeout(Duration::from_secs(8), cmd.output())
        .await
        .map_err(|_| Code("project_unavailable"))?
        .map_err(|_| Code("project_unavailable"))
}

pub(super) async fn tip(root: &Path, branch: &str) -> Res<Option<String>> {
    if !root.is_absolute() {
        return Err(Code("project_unavailable"));
    }
    if !git(root, &["check-ref-format", branch])
        .await?
        .status
        .success()
    {
        return Err(INVALID);
    }
    let out = git(root, &["show-ref", "--verify", "--hash", branch]).await?;
    if !out.status.success() {
        return if git(root, &["show-ref", "--exists", branch])
            .await?
            .status
            .code()
            == Some(2)
        {
            Ok(None)
        } else {
            Err(Code("base_unavailable"))
        };
    }
    let sha = std::str::from_utf8(&out.stdout)
        .ok()
        .and_then(|s| s.strip_suffix('\n'))
        .filter(|s| {
            matches!(s.len(), 40 | 64)
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .ok_or(Code("base_unavailable"))?;
    let kind = git(root, &["cat-file", "-t", sha]).await?;
    if !kind.status.success() || kind.stdout != b"commit\n" {
        return Err(Code("base_unavailable"));
    }
    Ok(Some(sha.to_owned()))
}

pub(super) fn terminal(a: &LeaderAttempt) -> bool {
    match a.status {
        LeaderAttemptStatus::Completed => a.error_code.is_none(),
        LeaderAttemptStatus::Failed => a
            .error_code
            .is_some_and(|c| c != PlanTurnErrorCode::HostInterrupted),
        LeaderAttemptStatus::Interrupted => {
            a.error_code == Some(PlanTurnErrorCode::HostInterrupted)
        }
        _ => false,
    }
}
