//! Local Worker-only settings. No provider setup, ambient credentials or new
//! database state. The catalog remains exclusively about installation.
mod http;
mod probe;
mod store;
mod wire;

use axum::Router;
#[cfg(test)]
use sakti_runtime_contract::RunErrorCode;
#[cfg(test)]
use std::path::Path;
use std::{future::Future, net::SocketAddr, path::PathBuf, pin::Pin, sync::Arc, time::Duration};

#[derive(Clone, Copy)]
struct Slot {
    agent: &'static str,
    provider: &'static str,
    field: Option<&'static str>,
}

const fn managed(agent: &'static str, provider: &'static str, field: &'static str) -> Slot {
    Slot {
        agent,
        provider,
        field: Some(field),
    }
}

// Also the public ordering. Never interpolate a URL/path/header from a request.
const SLOTS: [Slot; 8] = [
    managed("antigravity", "google", "GEMINI_API_KEY"),
    managed("codex", "openai", "OPENAI_API_KEY"),
    Slot {
        agent: "mistral-vibe",
        provider: "mistral",
        field: None,
    },
    managed("pi", "anthropic", "ANTHROPIC_API_KEY"),
    managed("pi", "google", "GEMINI_API_KEY"),
    managed("pi", "mistral", "MISTRAL_API_KEY"),
    managed("pi", "openai", "OPENAI_API_KEY"),
    managed("pi", "openrouter", "OPENROUTER_API_KEY"),
];

fn index(agent: &str, provider: &str) -> Option<usize> {
    SLOTS
        .iter()
        .position(|s| s.agent == agent && s.provider == provider && s.field.is_some())
}

pub(crate) type Probe = Arc<
    dyn Fn(&'static str, String) -> Pin<Box<dyn Future<Output = Option<u16>> + Send>> + Send + Sync,
>;

pub(crate) fn router(data_root: PathBuf, bound_address: SocketAddr) -> Router {
    router_with(data_root, bound_address, probe::provider(), probe::TIMEOUT)
}

pub(crate) fn router_with(
    data_root: PathBuf,
    bound_address: SocketAddr,
    probe: Probe,
    timeout: Duration,
) -> Router {
    http::routes(data_root, bound_address, probe, timeout)
}

/// The caller is the blocking launch preparer. Missing key is not a reason to
/// inherit the Host environment or borrow a different agent's credential.
#[cfg(test)]
#[allow(dead_code, reason = "Retained for the standalone credential suite")]
pub(crate) fn read_pi_key(
    data_root: &Path,
    provider_id: &str,
) -> Result<Option<String>, RunErrorCode> {
    let Some(i) = index("pi", provider_id) else {
        return Ok(None);
    };
    store::read(data_root, SLOTS[i]).map_err(|_| RunErrorCode::Unavailable)
}
