mod antigravity;
pub(crate) mod codex;
pub(crate) mod native_tools;
pub(crate) mod pi;
pub(crate) mod vibe;
use sakti_runtime_contract::RunErrorCode as Code;
use std::path::Path;
use tokio::process::Command;
/// Carried from preparation to the handshake for the very same process.
/// An executable path, install receipt or version alone is not a policy grant.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Profile {
    Unverified,
    RestrictedVibe,
}

pub(super) fn environment(key: &str, cmd: &mut Command, root: &Path) -> Result<Profile, Code> {
    match key {
        "antigravity" => antigravity::prepare(cmd),
        "pi" => pi::prepare(cmd),
        "codex" => codex::prepare(cmd),
        "mistral-vibe" => {
            vibe::prepare(cmd, root)?;
            return Ok(Profile::RestrictedVibe);
        }
        _ => return Err(Code::Unavailable),
    }
    Ok(Profile::Unverified)
}

pub(super) fn enforces_no_tools(
    profile: Profile,
    key: &str,
    name: Option<&str>,
    version: Option<&str>,
    _exe: &Path,
) -> bool {
    #[cfg(test)]
    if key != "mistral-vibe" && test_peer(_exe) {
        return true;
    }
    profile == Profile::RestrictedVibe
        && key == "mistral-vibe"
        && name == Some("@mistralai/mistral-vibe")
        && version == Some("3.2.1")
}
pub(super) fn sign_in(key: &str) -> &'static str {
    match key {
        "pi" => "Run pi and sign in with /login, then check again.",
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
