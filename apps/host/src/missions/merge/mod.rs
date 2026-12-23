//! Ordered local Mission merge. Only the Host owning the data lock opens this service.
mod git;
mod http;
mod recovery;
mod store;

use std::{future::Future, path::PathBuf, pin::Pin, sync::Arc};

use sakti_protocol::AgentSelection;
use sakti_runtime_contract::RunFailure;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, Notify, watch};
use uuid::Uuid;

use crate::{
    builds::git::{Location, Stop},
    lifecycle_contract::{ReviewInput, ReviewVerdict},
};

pub(crate) use http::router;
#[cfg(test)]
pub(crate) use store::SCHEMA;
pub(crate) use store::{assessment_input_sqlx, assessment_pins};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Conflict {
    pub(crate) conflict_tree: String,
    pub(crate) paths: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct RepairRequest {
    pub(crate) operation_id: String,
    pub(crate) input: ReviewInput,
    pub(crate) project_id: String,
    pub(crate) evidence: Conflict,
    pub(crate) leader: AgentSelection,
}

impl RepairRequest {
    /// Correlation only. The Host independently proves the candidate's semantics.
    pub(crate) fn evidence_id(&self, candidate: &str) -> Result<String, String> {
        let bytes = serde_json::to_vec(&("json-whitespace-v1", self, candidate))
            .map_err(|_| "receipt_unavailable")?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }
}

pub(crate) enum RepairOutcome {
    /// No candidate and no Git effect; only an explicit human recovery may run the advisory again.
    AssessmentParked,
    Equivalent {
        candidate_commit: String,
        evidence_id: String,
    },
    RequiresReview {
        reason: String,
    },
}

// The production adapter must use request.leader unchanged and stop/reap before returning.
// Never grant a different runtime or permission mode when the requested one is unavailable.
type RepairFuture = Pin<Box<dyn Future<Output = Result<RepairOutcome, RunFailure>> + Send>>;
pub(crate) type RepairPort =
    Arc<dyn Fn(RepairRequest, watch::Receiver<bool>) -> RepairFuture + Send + Sync>;

#[derive(Clone, Serialize, Deserialize)]
struct Acceptance {
    request: RepairRequest,
    candidate: String,
    evidence_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Member {
    project: String,
    location: Location,
    base: String,
    branch: String,
    tree: PathBuf,
    directory: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Authority {
    input: ReviewInput,
    verdict: ReviewVerdict,
    members: Vec<Member>,
    leader: AgentSelection,
}

#[derive(Clone)]
struct Job {
    id: String,
    scope: Authority,
    version: i64,
    repair: Option<String>,
    recovering: bool,
}

#[derive(Clone)]
pub(crate) struct Service {
    root: Arc<PathBuf>,
    repair: RepairPort,
    wake: Arc<Notify>,
    owner: Arc<Mutex<()>>,
}

#[derive(Debug, Clone, Copy)]
struct Error(&'static str);
type Res<T> = Result<T, Error>;
const DB: Error = Error("store_unavailable");
const STALE: Error = Error("stale_state");
const INVALID: Error = Error("invalid_request");

impl From<reylo::sqlx::Error> for Error {
    fn from(_: reylo::sqlx::Error) -> Self {
        DB
    }
}

fn id(raw: &str) -> Res<String> {
    let u = Uuid::try_parse(raw).map_err(|_| INVALID)?;
    if raw.len() != 36 || u.get_version_num() != 4 || u.get_variant() != uuid::Variant::RFC4122 {
        return Err(INVALID);
    }
    Ok(u.to_string())
}

pub(crate) async fn open(root: PathBuf, repair: RepairPort) -> Result<Service, String> {
    let check_root = root.clone();
    tokio::task::spawn_blocking(move || crate::builds::git::exact(&check_root).map(|_| ()))
        .await
        .map_err(|_| DB.0)?
        .map_err(|_| DB.0)?;
    // Even queued work from a previous Host needs explicit re-approval. Do not race
    // the Build startup audit by checking repositories until the pump is mounted.
    store::park(&root).await.map_err(|_| DB.0)?;
    Ok(Service {
        root: Arc::new(root),
        repair,
        wake: Arc::default(),
        owner: Arc::default(),
    })
}

fn stopping(stop: &Stop) -> bool {
    *stop.borrow() || stop.has_changed().is_err()
}

impl Service {
    pub(crate) async fn run_pending(&self, stop: Stop) -> Result<(), String> {
        let _owner = self.owner.try_lock().map_err(|_| "merge_in_progress")?;
        while !stopping(&stop) {
            if let Some(job) = self
                .write(|db| Box::pin(store::claim(db)))
                .await
                .map_err(|e| e.0)?
            {
                let input = &job.scope.input;
                tracing::info!(event = "merge_operation_started", mission_id = %input.build.mission_id,
                    build_id = %input.build.build_id, review_id = %input.review_id,
                    operation_id = %job.id, recovering = job.recovering, repair = job.repair.is_some());
                match self.drive(&job, &stop).await {
                    Ok(()) => {}
                    Err(Error("stale_state")) => {
                        let stale = job.clone();
                        self.write(move |db| {
                            Box::pin(async move { store::quarantine(db, &stale).await })
                        })
                        .await
                        .map_err(|e| e.0)?;
                    }
                    Err(e) => {
                        tracing::error!(event = "merge_operation_failed", mission_id = %input.build.mission_id,
                            build_id = %input.build.build_id, operation_id = %job.id, code = e.0);
                        return Err(e.0.into());
                    }
                }
                self.log_outcome(&job).await;
            } else {
                tokio::select! {
                    () = self.wake.notified() => {},
                    () = crate::builds::git::stopped(stop.clone()) => break,
                }
            }
        }
        Ok(())
    }

    async fn log_outcome(&self, job: &Job) {
        let operation = job.id.clone();
        let state = async {
            use crate::db::{self, Policy};
            let mut db =
                db::connect_sqlite(&self.root.join("host.sqlite3"), Policy::Observation).await?;
            reylo::sqlx::query_scalar::<_, String>(
                "SELECT state FROM mission_merge_operations WHERE operation_id=?",
            )
            .bind(operation)
            .fetch_one(&mut db)
            .await
        }
        .await;
        let input = &job.scope.input;
        match state.as_deref() {
            Ok(state @ ("done" | "awaiting_approval")) => {
                tracing::info!(event = "merge_operation_finished",
                mission_id = %input.build.mission_id, build_id = %input.build.build_id,
                review_id = %input.review_id, operation_id = %job.id, state)
            }
            Ok(state) => tracing::warn!(event = "merge_operation_stopped",
                mission_id = %input.build.mission_id, build_id = %input.build.build_id,
                review_id = %input.review_id, operation_id = %job.id, state),
            Err(_) => {
                tracing::error!(event = "merge_outcome_unavailable", operation_id = %job.id, code = DB.0)
            }
        }
    }
}

// A test child blocks at a durable boundary; the parent kills it, not the process running
// the suite. Production has neither environment-controlled barriers nor alternate Git paths.
#[cfg(test)]
async fn checkpoint(root: &std::path::Path, stage: &str) {
    if std::env::var("SAKTI_MERGE_CHILD_STAGE").as_deref() == Ok(stage) {
        std::fs::write(root.join("reached"), stage).unwrap();
        while !root.join("release").exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }
}

#[cfg(not(test))]
async fn checkpoint(_: &std::path::Path, _: &str) {}

#[cfg(test)]
mod tests;
