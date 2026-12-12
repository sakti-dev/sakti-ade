mod antigravity;
mod codex;
pub(super) mod pi;
mod vibe;
use sakti_runtime_contract::RunErrorCode as Code;
use std::path::Path;
use tokio::process::Command;
pub(super) fn environment(key: &str, cmd: &mut Command, root: &Path) -> Result<(), Code> {
    match key {
        "antigravity" => antigravity::prepare(cmd),
        "pi" => pi::prepare(cmd),
        "codex" => codex::prepare(cmd),
        "mistral-vibe" => return vibe::prepare(cmd, root),
        _ => return Err(Code::Unavailable),
    }
    Ok(())
}
/// True only for a launch with independently established *effective* policy.
/// ACP initialize and session config report no exhaustive inventory of local tools,
/// hooks, and provider-side execution. Do not turn an install receipt or self-
/// reported version into a policy certificate. The byte-pinned peer is test-only.
pub(super) fn enforces_no_tools(_key: &str, _version: Option<&str>, _exe: &Path) -> bool {
    #[cfg(test)]
    {
        if test_peer(_exe) {
            return true;
        }
    }
    false
}
pub(super) fn sign_in(key: &str) -> &'static str {
    match key {
        "pi" => "Run pi-acp --terminal-login to sign in.",
        "mistral-vibe" => "Set up the managed Vibe profile in your terminal.",
        "codex" => "Sign in to Codex in your terminal.",
        _ => "Sign in to Antigravity in your terminal.",
    }
}

#[cfg(test)]
pub(super) fn test_peer(path: &Path) -> bool {
    const PEER: &[u8] = include_bytes!("../testing/peer.py");
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == PEER.len() as u64)
        && std::fs::read(path).is_ok_and(|b| b == PEER)
}
