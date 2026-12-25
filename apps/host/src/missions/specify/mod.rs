//! Mission-scoped Specify service. Migrations and the legacy first attempt belong to the integrator.
mod artifacts;
mod context;
mod dispatch;
mod http;
pub(crate) mod references;
mod store;
pub(crate) mod unified;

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
pub(crate) use references::parse_proposal;
pub(crate) async fn saved_deliverables(
    db: &mut reylo::sqlx::SqliteConnection,
    mission: &str,
    revision: u32,
) -> Result<Option<Vec<sakti_protocol::Deliverable>>, &'static str> {
    Ok(store::revision_sqlx(db, mission, revision)
        .await
        .map_err(|error| error.code())?
        .content
        .deliverables)
}
pub(crate) type PortFuture<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;
type Port<I, O> = Arc<dyn Fn(I) -> PortFuture<O> + Send + Sync>;
type SqliteWrite<'a, T> = Pin<Box<dyn Future<Output = ResultOf<T>> + Send + 'a>>;

pub(crate) type GraphFn = for<'a> fn(
    &'a mut reylo::sqlx::SqliteConnection,
    &'a str,
    &'a str,
) -> Pin<
    Box<dyn Future<Output = reylo::sqlx::Result<serde_json::Value>> + Send + 'a>,
>;

#[derive(Clone)]
pub(crate) struct Ports {
    pub mission: Port<String, Mission>,
    pub validate_agent: Port<AgentSelection, AgentSelection>,
    pub run: RunPort,
    // Project the effective DAG on the same read snapshot as the pinned Build.
    pub graph: GraphFn,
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
pub(crate) type PendingReview = Arc<OnceLock<u32>>;
// One typed draft slot: the exact Specification body and document selection are
// staged together, never as competing proposal kinds.
pub(crate) type PendingProposal = Arc<OnceLock<references::Proposal>>;
// A submitted plan set is staged for the turn and persisted only after success.
pub(crate) type PendingSubmit = Arc<OnceLock<sakti_protocol::SubmitOrchestration>>;
type LeaderTools = Arc<
    dyn Fn(&Mission, &RunRequest, u32, PendingProposal) -> (RunPort, PendingSubmit, PendingReview)
        + Send
        + Sync,
>;

// Installed only by production composition. Standalone Specify fixtures do not
// need a scheduler or a toolkit harness.
type AdjustmentTools = Arc<
    dyn for<'a> Fn(
            &'a mut reylo::sqlx::SqliteConnection,
            &'a Mission,
            &'a sakti_protocol::MissionTurn,
        ) -> Pin<
            Box<dyn Future<Output = reylo::sqlx::Result<Option<RunPort>>> + Send + 'a>,
        > + Send
        + Sync,
>;

pub(crate) struct UnifiedTurn {
    pub mission: Mission,
    pub turn: sakti_protocol::MissionTurn,
    pub request: RunRequest,
    pub revision: u32,
    pub proposal: PendingProposal,
    pub submit: PendingSubmit,
    pub launch: Arc<OnceLock<serde_json::Value>>,
}
type UnifiedTools = Arc<dyn Fn(UnifiedTurn) -> PortFuture<RunPort> + Send + Sync>;
type FinishUnified =
    for<'a> fn(
        &'a mut reylo::sqlx::SqliteConnection,
        &'a str,
        bool,
        Option<&'a serde_json::Value>,
    ) -> Pin<Box<dyn Future<Output = reylo::sqlx::Result<()>> + Send + 'a>>;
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
pub(crate) enum Fault {
    Code(&'static str),
    Stale(Box<MissionSpecification>),
}
type ResultOf<T> = Result<T, Fault>;
const STORE: Fault = Fault::Code("store_unavailable");
const INVALID: Fault = Fault::Code("invalid_request");
const LARGE: Fault = Fault::Code("request_too_large");

impl Fault {
    pub(crate) fn code(&self) -> &'static str {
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
impl From<reylo::sqlx::Error> for Fault {
    fn from(_: reylo::sqlx::Error) -> Self {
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

pub(crate) async fn open(data_dir: &Path, ports: Ports) -> Result<Specify, String> {
    use crate::db::{self, Policy::Delivery};

    let root = tokio::fs::canonicalize(data_dir)
        .await
        .map_err(|_| STORE.code())?;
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
    let file = service.0.root.join("host.sqlite3");
    db::write_sqlite(&file, Delivery, store::recover)
        .await
        .map_err(|_| STORE.code())?;
    // Mirrors are expendable. A bad mirror must never hide valid SQLite state.
    let repair = async {
        let mut db = db::connect_sqlite(&file, Delivery).await?;
        artifacts::repair_all(&service.0.root, &mut db).await
    };
    if repair.await.is_err() {
        tracing::warn!("Specify revision mirrors require repair");
    }
    Ok(service)
}

#[allow(
    dead_code,
    reason = "Standalone Specify tests don't mount toolkit grants"
)]
// Every executable step must carry a selection the Host can actually run.
// Provider defaults deliberately fail here: the plan previews the exact agent.
pub(crate) fn submission_agents(
    modes: &sakti_protocol::OrchestrationModes,
) -> Vec<sakti_protocol::AgentConfiguration> {
    use sakti_protocol::OrchestrationMode;

    let mut agents = vec![modes.seq.builder.clone()];
    for mode in [
        OrchestrationMode::Seq,
        OrchestrationMode::Dag,
        OrchestrationMode::Max,
    ] {
        agents.extend(
            modes
                .steps(mode)
                .iter()
                .filter_map(|step| step.agent().cloned()),
        );
    }
    agents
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
        finish: FinishUnified,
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

    async fn read_sqlx<T>(
        &self,
        read: impl AsyncFnOnce(&mut reylo::sqlx::SqliteConnection) -> ResultOf<T>,
    ) -> ResultOf<T> {
        use reylo::sqlx::Connection as _;

        let file = self.0.root.join("host.sqlite3");
        let mut db = crate::db::connect_sqlite(&file, crate::db::Policy::Delivery).await?;
        let mut tx = db.begin().await?;
        let result = read(&mut tx).await?;
        tx.commit().await?;
        Ok(result)
    }
    async fn write_sqlx<T: Send + 'static>(
        &self,
        write: impl for<'a> FnOnce(&'a mut reylo::sqlx::SqliteConnection) -> SqliteWrite<'a, T>
        + Send
        + 'static,
    ) -> ResultOf<T> {
        use reylo::sqlx::Connection as _;

        let file = self.0.root.join("host.sqlite3");
        // Once admitted, the write owns its transaction even if the HTTP waiter disconnects.
        tokio::spawn(async move {
            let mut db = crate::db::connect_sqlite(&file, crate::db::Policy::Delivery).await?;
            let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
            let result = write(&mut tx).await?;
            tx.commit().await?;
            Ok(result)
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
    pub(crate) async fn build_preview_revision(
        &self,
        mission_id: String,
        revision: u32,
    ) -> Result<Option<SpecificationRevision>, String> {
        let id = context::uuid(&mission_id).map_err(|e| e.code())?;
        self.read_sqlx(async move |db| {
            let approved = reylo::sqlx::query_scalar::<_, Option<u32>>(
                "SELECT approved_revision FROM mission_delivery_gate WHERE mission_id=?",
            )
            .bind(&id)
            .fetch_optional(&mut *db)
            .await?
            .flatten();
            if approved != Some(revision)
                && !store::submission_sqlx(db, &id)
                    .await?
                    .is_some_and(|submission| submission.revision == revision)
            {
                return Ok(None);
            }
            references::load_sqlx(db, &id, revision).await?;
            Ok(Some(store::revision_sqlx(db, &id, revision).await?))
        })
        .await
        .map_err(|e| e.code().to_owned())
    }

    // Durable authorization an orchestration launch reads after approval.
    pub(crate) async fn approved_orchestration(
        &self,
        mission_id: String,
    ) -> Result<
        Option<(
            sakti_protocol::OrchestrationSubmission,
            sakti_protocol::OrchestrationMode,
        )>,
        String,
    > {
        let id = context::uuid(&mission_id).map_err(|e| e.code())?;
        self.read_sqlx(async move |db| store::approved_submission_sqlx(db, &id).await)
            .await
            .map_err(|e| e.code().to_owned())
    }

    pub(crate) async fn read_approved_orchestration(
        db: &mut reylo::sqlx::SqliteConnection,
        id: &str,
    ) -> Result<
        Option<(
            sakti_protocol::OrchestrationSubmission,
            sakti_protocol::OrchestrationMode,
        )>,
        String,
    > {
        store::approved_submission_sqlx(db, id)
            .await
            .map_err(|e| e.code().to_owned())
    }

    // The one atomic authorization the Build approval endpoint performs: accept
    // the displayed submission for the current revision with one mode, or replay
    // an already accepted request. Never retarget a stale card.
    #[cfg(test)]
    pub(crate) async fn approve_orchestration(
        &self,
        mission_id: String,
        mut approve: sakti_protocol::ApproveOrchestration,
    ) -> Result<sakti_protocol::OrchestrationSubmission, String> {
        let mission = context::uuid(&mission_id).map_err(|e| e.code())?;
        approve.request_id = context::uuid(&approve.request_id).map_err(|e| e.code())?;
        approve.submission_id = context::uuid(&approve.submission_id).map_err(|e| e.code())?;
        if approve.revision == 0 {
            return Err(INVALID.code().into());
        }
        let op = store::Op {
            id: approve.request_id.clone(),
            mission,
            kind: "orchestration_approval",
            payload: serde_json::to_string(&approve).map_err(|_| STORE.code())?,
        };
        self.write_sqlx(move |db| {
            Box::pin(async move { store::approve_orchestration_sqlx(db, &op).await })
        })
        .await
        .map_err(|e| e.code().to_owned())
    }

    // Mirrors the joined Leader turn boundary for focused regression tests: the
    // same capture, compare-and-set write, and authoritative Host notice.
    #[cfg(test)]
    pub(crate) async fn save_leader_proposal(
        &self,
        mission: Mission,
        turn: &sakti_protocol::MissionTurn,
        expected: u32,
        proposal: references::Proposal,
    ) -> Result<Option<SpecificationRevision>, String> {
        let captured =
            match references::capture_proposal(self, mission.clone(), turn, expected, proposal)
                .await
            {
                Ok(captured) => captured,
                Err(error) => {
                    let reason = error.code().to_owned();
                    let (mission_id, turn_id) = (mission.mission_id.clone(), turn.turn_id.clone());
                    self.write_sqlx(move |db| {
                        Box::pin(async move {
                            store::append_notice(
                                db,
                                &mission_id,
                                &turn_id,
                                &store::not_saved_notice(&reason),
                            )
                            .await
                        })
                    })
                    .await
                    .map_err(|e| e.code().to_owned())?;
                    return Ok(None);
                }
            };
        let (mission_id, turn_id, selection) = (
            mission.mission_id.clone(),
            turn.turn_id.clone(),
            turn.selection.clone(),
        );
        let revision = self
            .write_sqlx(move |db| {
                Box::pin(async move {
                    store::publish_proposal(db, &mission_id, &turn_id, &selection, Ok(captured))
                        .await
                })
            })
            .await
            .map_err(|e| e.code().to_owned())?;
        if let Some(saved) = revision.clone() {
            self.materialize(saved).await;
        }
        Ok(revision)
    }

    #[cfg(test)]
    pub(crate) async fn save_leader_submission(
        &self,
        mission: Mission,
        turn: &sakti_protocol::MissionTurn,
        expected: u32,
        submit: sakti_protocol::SubmitOrchestration,
    ) -> Result<Option<sakti_protocol::OrchestrationSubmission>, String> {
        // Reject a plan set whose exact provider or model the Host cannot run.
        for configuration in submission_agents(&submit.modes) {
            let selection = AgentSelection {
                configuration,
                profile_id: None,
            };
            let resolved = (self.0.ports.validate_agent)(selection.clone())
                .await
                .map_err(Fault::port)
                .map_err(|e| e.code().to_owned())?;
            if resolved != selection {
                return Err("unsupported_configuration".into());
            }
        }
        let (mission_id, turn_id) = (mission.mission_id.clone(), turn.turn_id.clone());
        self.write_sqlx(move |db| {
            Box::pin(async move {
                store::publish_submission(db, &mission_id, &turn_id, expected, submit).await
            })
        })
        .await
        .map_err(|e| e.code().to_owned())
    }
}
