//! Managed Worker inventory. A no-tools probe (possibly from PATH) is not an install.
use crate::{
    harnesses::{self, Harnesses},
    worker_runtime_contract::{
        CapabilityCatalog, Enforcement, Mode, ModeCapability, ProviderCapability, Resume,
    },
};
use axum::{
    Json, Router, ServiceExt,
    body::{Body, to_bytes},
    extract::State,
    http::{Request, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use sakti_protocol::AgentInstallation;
use sakti_runtime_contract::RunErrorCode as Code;
use std::{
    future::poll_fn,
    sync::{Arc, OnceLock},
};
use tokio::{runtime::Handle, task::spawn_blocking};

pub(crate) type CapabilityProbe = Arc<dyn Fn(&Harnesses) -> ProviderCapability + Send + Sync>;

pub(super) const VIBE: &str = "mistral-vibe";
pub(super) const VIBE_VERSION: &str = "3.2.1";

// Harnesses keeps status/registry private. Use its installation handler
// in-process, not over loopback. No probe, install, PATH fallback or auth.
async fn request<S: ServiceExt<Request<Body>>>(
    mut service: S,
    request: Request<Body>,
) -> Result<S::Response, S::Error> {
    poll_fn(|cx| service.poll_ready(cx)).await?;
    service.call(request).await
}

async fn installed(harnesses: Harnesses) -> Option<bool> {
    let req = Request::get("/v1/agents/mistral-vibe/installation")
        .body(Body::empty())
        .ok()?;
    let response = request(harnesses::router(harnesses), req).await.ok()?;
    if response.status() != StatusCode::OK {
        return None;
    }
    let bytes = to_bytes(response.into_body(), 16 * 1024).await.ok()?;
    let status: AgentInstallation = serde_json::from_slice(&bytes).ok()?;
    (status.agent_id == VIBE).then_some(status.active_version.as_deref() == Some(VIBE_VERSION))
}

/// Both callers use the blocking pool. Pin the provider behind each closure,
/// not its readiness, which must be measured again even on an immediate retry.
pub(super) struct Inventory {
    harnesses: Harnesses,
    probes: Vec<CapabilityProbe>,
    keys: OnceLock<Vec<String>>,
}

impl Inventory {
    pub(super) fn new(harnesses: Harnesses, probes: Vec<CapabilityProbe>) -> Self {
        Self {
            harnesses,
            probes,
            keys: OnceLock::new(),
        }
    }

    pub(super) fn vibe(&self) -> Result<ProviderCapability, Code> {
        let ready = Handle::current()
            .block_on(installed(self.harnesses.clone()))
            .ok_or(Code::Unavailable)?;
        Ok(ProviderCapability {
            agent_id: VIBE.into(),
            ready,
            modes: vec![ModeCapability {
                mode: Mode::FullAccess,
                enforcement: Enforcement::Native,
                restart_on_change: true,
                pending_action_resume: Resume::NoPendingAction,
            }],
            blocker: (!ready).then(|| "runtime_unavailable".into()),
        })
    }

    // Keep registration order here: each row indexes exactly one injected port.
    pub(super) fn extra(&self) -> Result<Vec<ProviderCapability>, Code> {
        if self.probes.len() > 4 {
            return Err(Code::PolicyUnsupported);
        }
        let mut keys = Vec::new();
        let mut rows = Vec::new();
        for probe in &self.probes {
            let mut row = probe(&self.harnesses);
            if !matches!(row.agent_id.as_str(), "pi" | "codex" | "antigravity" | VIBE)
                || (row.agent_id == VIBE
                    && (row.modes.len() != 3
                        || row
                            .modes
                            .iter()
                            .any(|m| m.enforcement != Enforcement::HostBridge)))
                || keys.contains(&row.agent_id)
                || row.modes.len() > 3
            {
                return Err(Code::PolicyUnsupported);
            }
            keys.push(row.agent_id.clone());
            normalize(&mut row)?;
            rows.push(row);
        }
        if self.keys.get_or_init(|| keys.clone()) != &keys {
            return Err(Code::PolicyUnsupported);
        }
        Ok(rows)
    }

    fn catalog(&self) -> Result<CapabilityCatalog, Code> {
        let mut providers = self.extra()?;
        if providers
            .iter()
            .any(|p| p.blocker.as_deref() == Some("store_unavailable"))
        {
            return Err(Code::Unavailable);
        }
        if !providers.iter().any(|r| r.agent_id == VIBE) {
            providers.push(self.vibe()?);
        }
        providers.sort_by(|a, b| a.agent_id.cmp(&b.agent_id));
        Ok(CapabilityCatalog { providers })
    }
}

fn normalize(row: &mut ProviderCapability) -> Result<(), Code> {
    // A failed read must fail the catalog as a whole, not disable other
    // providers during dispatch. This sentinel never reaches public JSON.
    if row.blocker.as_deref() == Some("store_unavailable") {
        row.ready = false;
        return Ok(());
    }
    row.modes.sort_by_key(|m| match m.mode {
        Mode::AskForApproval => 0,
        Mode::AcceptEdits => 1,
        Mode::FullAccess => 2,
    });
    if row.modes.windows(2).any(|p| p[0].mode == p[1].mode)
        || row.modes.iter().any(|m| {
            !m.restart_on_change
                || match m.mode {
                    Mode::FullAccess => {
                        (row.agent_id == "antigravity" && m.enforcement == Enforcement::HostBridge)
                            || m.pending_action_resume != Resume::NoPendingAction
                    }
                    Mode::AskForApproval | Mode::AcceptEdits => {
                        !matches!(row.agent_id.as_str(), "pi" | "codex" | VIBE)
                            || m.enforcement != Enforcement::HostBridge
                            || m.pending_action_resume != Resume::RequiresFreshApproval
                    }
                }
        })
    {
        return Err(Code::PolicyUnsupported);
    }
    // Installation and source support are independent. Never copy provider
    // diagnostics (including paths) to the public wire.
    row.blocker = if row.modes.is_empty() {
        Some("policy_unsupported".into())
    } else if !row.ready {
        Some("runtime_unavailable".into())
    } else if row.blocker.is_some() {
        return Err(Code::PolicyUnsupported);
    } else {
        None
    };
    Ok(())
}

pub(crate) fn router(harnesses: Harnesses, capabilities: Vec<CapabilityProbe>) -> Router {
    Router::new()
        .route("/v1/worker-runtime-capabilities", get(catalog))
        .with_state(Arc::new(Inventory::new(harnesses, capabilities)))
}

async fn catalog(State(inventory): State<Arc<Inventory>>) -> Response {
    let headers = [(header::CACHE_CONTROL, "no-store")];
    match spawn_blocking(move || inventory.catalog()).await {
        Ok(Ok(value)) => (headers, Json(value)).into_response(),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            headers,
            Json(serde_json::json!({"code":"store_unavailable"})),
        )
            .into_response(),
    }
}
