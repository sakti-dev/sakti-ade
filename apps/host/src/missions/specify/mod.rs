//! Mission-scoped Specify service. Migrations and the legacy first attempt belong to the integrator.
mod artifacts;
mod context;
mod dispatch;
mod http;
mod references;
mod store;
pub(crate) mod unified;

use rusqlite::{Connection, TransactionBehavior};
use sakti_protocol::{
    AgentSelection, BuildPreparation, Mission, MissionSpecification, SpecificationRevision,
};
use sakti_runtime_contract::{RunPort, RunRequest};
use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, OnceLock},
};
use tokio::sync::{Mutex, Notify};

pub(crate) use http::router;
pub(crate) type PortFuture<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;
type Port<I, O> = Arc<dyn Fn(I) -> PortFuture<O> + Send + Sync>;

#[derive(Clone)]
pub(crate) struct Ports {
    pub mission: Port<String, Mission>,
    pub validate_agent: Port<AgentSelection, AgentSelection>,
    pub run: RunPort,
    // Project the effective DAG on the same read snapshot as the pinned Build.
    pub graph: fn(&Connection, &str, &str) -> rusqlite::Result<serde_json::Value>,
    pub build_preparation: Port<String, Option<BuildPreparation>>,
}

#[derive(Clone)]
pub(crate) struct Specify(Arc<Inner>);
#[derive(Clone)]
pub(crate) struct WeakSpecify(std::sync::Weak<Inner>);
impl WeakSpecify {
    pub(crate) fn upgrade(&self) -> Option<Specify> {
        self.0.upgrade().map(Specify)
    }
}
pub(crate) type PendingDraft = Arc<OnceLock<sakti_protocol::SpecificationContent>>;
pub(crate) type PendingReview = Arc<OnceLock<u32>>;
// Unset = no proposal, Some(None) = rejected/stale. Never turn a denied
// proposal into an unrelated automatic save via the structured fallback.
pub(crate) type PendingReferences = Arc<OnceLock<Option<serde_json::Value>>>;
pub(crate) type CheckReferences = Arc<dyn Fn(&serde_json::Value) -> bool + Send + Sync>;
type LeaderTools = Arc<
    dyn Fn(
            &Mission,
            &RunRequest,
            u32,
            PendingReferences,
            CheckReferences,
        ) -> (RunPort, PendingReview, PendingDraft)
        + Send
        + Sync,
>;

// Installed only by production composition. Standalone Specify fixtures do not
// need a scheduler or a toolkit harness.
type AdjustmentTools = Arc<
    dyn Fn(&Connection, &Mission, &sakti_protocol::MissionTurn) -> rusqlite::Result<Option<RunPort>>
        + Send
        + Sync,
>;

pub(crate) struct UnifiedTurn {
    pub mission: Mission,
    pub turn: sakti_protocol::MissionTurn,
    pub request: RunRequest,
    pub revision: u32,
    pub references: PendingReferences,
    pub validate: CheckReferences,
    pub draft: PendingDraft,
    pub review: PendingReview,
    pub launch: Arc<OnceLock<serde_json::Value>>,
}
type UnifiedTools = Arc<dyn Fn(UnifiedTurn) -> PortFuture<RunPort> + Send + Sync>;
type FinishUnified =
    fn(&Connection, &str, bool, Option<&serde_json::Value>) -> rusqlite::Result<()>;
struct Inner {
    unified: OnceLock<UnifiedTools>,
    finish_unified: OnceLock<FinishUnified>,
    root: PathBuf,
    ports: Ports,
    tools: OnceLock<LeaderTools>,
    adjustments: OnceLock<AdjustmentTools>,
    wake: Notify,
    // Serializes default resolution across awaits. SQLite remains the gate authority.
    accepting: Mutex<()>,
    // A concurrent duplicate must replay the winner, never sample a later checkout.
    resolving: Mutex<()>,
    driver: Mutex<()>,
}

#[derive(Debug)]
enum Fault {
    Code(&'static str),
    Stale(Box<MissionSpecification>),
}
type ResultOf<T> = Result<T, Fault>;
const STORE: Fault = Fault::Code("store_unavailable");
const INVALID: Fault = Fault::Code("invalid_request");
const LARGE: Fault = Fault::Code("request_too_large");

impl Fault {
    fn code(&self) -> &'static str {
        match self {
            Self::Code(s) => s,
            Self::Stale(_) => "specification_conflict",
        }
    }
    fn port(s: String) -> Self {
        match s.as_str() {
            "mission_not_found" => Self::Code("mission_not_found"),
            "unknown_agent" => Self::Code("unknown_agent"),
            "agent_unavailable" => Self::Code("agent_unavailable"),
            "unsupported_configuration" => Self::Code("unsupported_configuration"),
            "profile_mismatch" => Self::Code("profile_mismatch"),
            "policy_unsupported" => Self::Code("policy_unsupported"),
            "invalid_request" => INVALID,
            "request_too_large" => LARGE,
            _ => STORE,
        }
    }
}
impl From<rusqlite::Error> for Fault {
    fn from(_: rusqlite::Error) -> Self {
        STORE
    }
}
impl From<serde_json::Error> for Fault {
    fn from(_: serde_json::Error) -> Self {
        STORE
    }
}
impl From<std::io::Error> for Fault {
    fn from(_: std::io::Error) -> Self {
        STORE
    }
}

pub(crate) fn open(data_dir: &Path, ports: Ports) -> Result<Specify, String> {
    let root = data_dir.canonicalize().map_err(|_| STORE.code())?;
    let service = Specify(Arc::new(Inner {
        root,
        ports,
        unified: OnceLock::new(),
        finish_unified: OnceLock::new(),
        tools: OnceLock::new(),
        adjustments: OnceLock::new(),
        wake: Notify::new(),
        accepting: Mutex::new(()),
        resolving: Mutex::new(()),
        driver: Mutex::new(()),
    }));
    let mut c = store::connect(&service.0.root).map_err(|e| e.code())?;
    store::recover(&mut c).map_err(|e| e.code())?;
    // Mirrors are expendable. A bad mirror must never hide valid SQLite state.
    if artifacts::repair_all(&service.0.root, &c).is_err() {
        tracing::warn!("Specify revision mirrors require repair");
    }
    Ok(service)
}

#[allow(
    dead_code,
    reason = "Standalone Specify tests don't mount toolkit grants"
)]
pub(crate) fn valid_tool_draft(
    content: &sakti_protocol::SpecificationContent,
    projects: &[String],
) -> bool {
    context::validate_content(&mut content.clone()).is_ok()
        && content
            .projects
            .iter()
            .all(|item| projects.contains(&item.project_id))
        && (content.verification_check.is_none() || projects.len() == 1)
}

impl Specify {
    pub(crate) fn recovery_root(&self) -> &Path {
        &self.0.root
    }

    pub(crate) fn notify_recovery(&self) {
        self.0.wake.notify_one();
    }

    pub(crate) async fn recovery_selection(
        &self,
        selection: AgentSelection,
    ) -> Result<AgentSelection, String> {
        (self.0.ports.validate_agent)(selection).await
    }

    pub(crate) fn downgrade(&self) -> WeakSpecify {
        WeakSpecify(Arc::downgrade(&self.0))
    }

    #[allow(dead_code, reason = "Installed by joined Host")]
    pub(crate) fn install_unified(
        &self,
        f: UnifiedTools,
        finish: fn(&Connection, &str, bool, Option<&serde_json::Value>) -> rusqlite::Result<()>,
    ) -> Result<(), String> {
        self.0
            .finish_unified
            .set(finish)
            .map_err(|_| "Leader settlement already installed")?;
        self.0
            .unified
            .set(f)
            .map_err(|_| "Unified Leader already installed".into())
    }

    #[allow(dead_code, reason = "Standalone Specify tests have no managed harness")]
    pub(crate) fn install_tools(&self, tools: LeaderTools) -> Result<(), String> {
        self.0
            .tools
            .set(tools)
            .map_err(|_| "Specify tools already set".to_owned())
    }

    #[allow(dead_code, reason = "Standalone Specify tests have no managed harness")]
    pub(crate) fn install_adjustments(&self, tools: AdjustmentTools) -> Result<(), String> {
        self.0
            .adjustments
            .set(tools)
            .map_err(|_| "Adjustment tools already set".to_owned())
    }

    async fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> ResultOf<T> + Send + 'static,
    ) -> ResultOf<T> {
        let root = self.0.root.clone();
        tokio::task::spawn_blocking(move || {
            let mut c = store::connect(&root)?;
            let tx = c.transaction()?;
            let result = f(&tx)?;
            tx.commit()?;
            Ok(result)
        })
        .await
        .map_err(|_| STORE)?
    }
    async fn write<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> ResultOf<T> + Send + 'static,
    ) -> ResultOf<T> {
        let root = self.0.root.clone();
        tokio::task::spawn_blocking(move || {
            let mut c = store::connect(&root)?;
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let value = f(&tx)?;
            tx.commit()?;
            Ok(value)
        })
        .await
        .map_err(|_| STORE)?
    }
    async fn mission(&self, id: &str) -> ResultOf<Mission> {
        let m = (self.0.ports.mission)(id.to_owned())
            .await
            .map_err(Fault::port)?;
        if m.mission_id != id || context::uuid(&m.conversation_id)? != m.conversation_id {
            return Err(STORE);
        }
        Ok(m)
    }
    async fn writable_hint(&self, m: &Mission) -> ResultOf<()> {
        if m.phase != sakti_protocol::MissionPhase::Specify
            || (self.0.ports.build_preparation)(m.mission_id.clone())
                .await
                .map_err(Fault::port)?
                .is_some()
        {
            return Err(Fault::Code("mission_not_in_specify"));
        }
        Ok(())
    }
    pub(crate) async fn approved_revision(
        &self,
        mission_id: String,
        revision: u32,
    ) -> Result<Option<SpecificationRevision>, String> {
        let id = context::uuid(&mission_id).map_err(|e| e.code())?;
        self.read(move |c| {
            if store::gate(c, &id)?.and_then(|g| g.approved) != Some(revision) {
                return Ok(None);
            }
            references::load(c, &id, revision)?;
            Ok(Some(store::revision(c, &id, revision)?))
        })
        .await
        .map_err(|e| e.code().to_owned())
    }
}

#[cfg(test)]
#[allow(dead_code, reason = "Used by the joined Leader integration test")]
pub(crate) fn unified_history_for_test(
    c: &Connection,
    m: &Mission,
    before: &str,
) -> Result<Vec<sakti_runtime_contract::ContextExchange>, String> {
    store::history(c, m, before).map_err(|e| e.code().into())
}
