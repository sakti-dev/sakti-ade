//! One service per locked Host data root. No migrations, Git integration or phase writes.
pub(crate) mod activity;
mod chat;
#[cfg(test)]
#[allow(
    dead_code,
    reason = "Only the Host unit test arms live instrumentation"
)]
pub(crate) mod conformance;
pub(crate) mod handoff;
mod http;
#[allow(
    dead_code,
    reason = "Managed native modes require pinned conformance before registration"
)]
pub(crate) mod native_resume;
#[allow(dead_code, reason = "Mounted by the joined Pi factory and migration")]
pub(crate) mod restricted;
mod runtime;
mod slots;
#[path = "../todos.rs"]
pub(crate) mod todos;
pub(crate) use slots::{Operation as WorkerSlot, SlotController};
mod store;
pub(crate) mod workspace;

use crate::{
    builds::git,
    db,
    lifecycle_contract::{AttemptKey, BuildKey, PermissionMode, SliceDeclaration},
    work_slices::store as slices,
    worker_runtime_contract::PermissionProof,
};
pub(crate) use http::router;
use reylo::sqlx::{self, SqliteConnection};
pub(crate) use runtime::managed_port;
use sakti_protocol::{AgentSelection, SpecificationRevision};
use sakti_runtime_contract::RunFailure;
use std::{future::Future, path::PathBuf, pin::Pin, sync::Arc, time::Duration};
use tokio::{
    sync::{Mutex, mpsc, oneshot, watch},
    task::JoinSet,
};

#[cfg(test)]
pub(crate) const SCHEMA: &str = concat!(
    include_str!("../../../tests/fixtures/schema/workers.sql"),
    include_str!("../../../tests/fixtures/schema/worker-user-controls.sql"),
    include_str!("../../../tests/fixtures/schema/worker-handoffs.sql"),
);

#[derive(Clone)]
pub(crate) struct WorkerRun {
    pub build: BuildKey,
    pub attempt: AttemptKey,
    pub selection: AgentSelection,
    pub native_epoch: Option<String>,
    pub data_root: PathBuf,
    pub cwd: PathBuf,
    pub permission_mode: PermissionMode,
    pub operation_id: String,
    pub slice: SliceDeclaration,
    pub specification: SpecificationRevision,
    pub required_skills: String,
    pub checkpoint: Option<String>,
    pub answer: Option<Answer>,
    pub(crate) follow_up: Option<FollowUp>,
}

impl WorkerRun {
    pub(crate) fn mission_workspace(&self) -> bool {
        self.attempt.slice_id == "builder"
            && self.cwd
                == crate::work_slices::trees::mission_path(
                    &self.data_root,
                    &self.build.mission_id,
                    &self.attempt.project_id,
                )
    }

    pub(crate) fn workspace_address_matches(&self) -> bool {
        self.mission_workspace()
            || self.cwd
                == crate::work_slices::trees::path(
                    &self.data_root,
                    &self.build.mission_id,
                    &self.attempt.attempt_id,
                )
    }
}

#[derive(Clone)]
pub(crate) struct FollowUp {
    pub message_sequence: u64,
    pub text: String,
    pub prior: Vec<CompletedChatTurn>,
}

#[derive(Clone, serde::Serialize)]
pub(crate) struct CompletedChatTurn {
    pub user: Option<String>,
    pub assistant: String,
}

#[derive(Clone)]
pub(crate) struct Answer {
    pub permission_id: String,
    #[allow(dead_code, reason = "Retained for legacy permission fixture ports")]
    pub allow: bool,
}

/// A process-backed adapter must await both launch and dispatch acknowledgements.
/// A Parked token proves safe continuation *before* any requested action, never
/// successful execution. Returning transfers a reaped tree or explicit ReapFailed.
#[allow(
    dead_code,
    reason = "Permission and checkpoint events are capability-dependent"
)]
#[derive(Debug)]
pub(crate) enum WorkerEvent {
    Launched(u32, oneshot::Sender<()>),
    Native(native_resume::Negotiation),
    Dispatch(oneshot::Sender<()>),
    Text(String),
    Activity(activity::Event),
    CompletionReport(String, oneshot::Sender<()>),
    Permission {
        permission_id: String,
        summary: String,
    },
    RequestAction {
        proof: PermissionProof,
        summary: String,
        ack: oneshot::Sender<bool>,
    },
    AuthorizeAction {
        proof: PermissionProof,
        ack: oneshot::Sender<bool>,
    },
    Parked(String),
    ReapFailed,
}

pub(crate) type WorkerPort = Arc<
    dyn Fn(
            WorkerRun,
            mpsc::Sender<WorkerEvent>,
            watch::Receiver<bool>,
        ) -> Pin<Box<dyn Future<Output = Result<(), RunFailure>> + Send>>
        + Send
        + Sync,
>;

#[derive(Clone)]
pub(crate) struct Service {
    db: slices::Store,
    port: WorkerPort,
    native: native_resume::Gate,
    pump: Arc<Mutex<()>>,
    workspace_jobs: Arc<std::sync::Mutex<std::collections::VecDeque<store::Job>>>,
    slots: Arc<SlotController>,
}

#[allow(
    dead_code,
    reason = "Standalone service owners allocate their own capacity"
)]
pub(crate) fn open(root: PathBuf, port: WorkerPort) -> Result<Service, String> {
    open_with_slots(root, port, Arc::default())
}

pub(super) fn contended(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(|e| e.code())
        .and_then(|code| code.parse::<i32>().ok())
        .is_some_and(|code| matches!(code & 0xff, 5 | 6))
}

#[cfg(test)]
pub(super) fn block_on_thread<T: Send + 'static>(
    fut: impl Future<Output = sqlx::Result<T>> + Send + 'static,
) -> sqlx::Result<T> {
    block_on_thread_impl(fut)
}

fn block_on_thread_impl<T: Send + 'static>(
    fut: impl Future<Output = sqlx::Result<T>> + Send + 'static,
) -> sqlx::Result<T> {
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(sqlx::Error::Io)?;
        rt.block_on(fut)
    })
    .join()
    .map_err(|_| sqlx::Error::Protocol("blocking sqlite worker panicked".into()))?
}

pub(crate) fn open_with_slots(
    root: PathBuf,
    port: WorkerPort,
    slots: Arc<SlotController>,
) -> Result<Service, String> {
    if !root.is_absolute() || root.canonicalize().ok().as_ref() != Some(&root) {
        return Err("invalid_configuration".into());
    }
    let root_dir = root.clone();
    block_on_thread_impl(async move {
        let file = root_dir.join("host.sqlite3");
        let mut c = db::connect_sqlite(&file, db::Policy::Worker).await?;
        // Read any live proof outside the transaction. The Host lock and
        // startup order exclude launches until this recovery has completed.
        let evidence = store::scope_evidence(&mut c, &root_dir).await?;
        drop(c);
        db::write_sqlite(&file, db::Policy::Worker, async move |tx| {
            store::recover(tx, &evidence).await
        })
        .await
    })
    .map_err(|_| "store_unavailable")?;
    Ok(Service {
        db: slices::Store(Arc::new(root)),
        port,
        pump: Arc::default(),
        workspace_jobs: Arc::default(),
        slots,
        native: native_resume::Gate::default(),
    })
}

fn stopping(stop: &git::Stop) -> bool {
    *stop.borrow() || stop.has_changed().is_err()
}

impl Service {
    pub(crate) fn enable_native_workers(&mut self, gate: native_resume::Gate) {
        self.native = gate;
    }

    async fn write<T>(
        &self,
        f: impl AsyncFnOnce(&mut SqliteConnection) -> sqlx::Result<T>,
    ) -> sqlx::Result<T> {
        self.db.write(db::Policy::Worker, f).await
    }

    pub(crate) async fn resume(&self, mission_id: &str, request_id: &str) -> Result<(), String> {
        let mid = slices::uuid(mission_id).ok_or("invalid_request")?;
        let request = slices::uuid(request_id).ok_or("invalid_request")?;
        match self
            .write(async move |c| store::resume(c, &mid, &request).await)
            .await
        {
            Ok(true) => Ok(()),
            Ok(false) => Err("mission_not_found".into()),
            Err(_) => Err("store_unavailable".into()),
        }
    }

    pub(crate) async fn run_pending(&self, stop: git::Stop) -> Result<(), String> {
        let _owner = self.pump.try_lock().map_err(|_| "worker_in_progress")?;
        let mut active = JoinSet::new();
        let (local, stopped) = watch::channel(false);
        let mut failed = false;
        while !failed && !stopping(&stop) {
            {
                let permit = self.slots.reserve();
                let slot = permit.is_some();
                let paused = self.slots.paused();
                let latched = stop.clone();
                let exact = if slot {
                    self.workspace_jobs
                        .lock()
                        .map_err(|_| "worker queue unavailable")?
                        .pop_front()
                } else {
                    None
                };
                let claimed = if let Some(job) = exact {
                    Ok(Some(job))
                } else {
                    self.write(async move |c| {
                        if stopping(&latched) {
                            return Ok(None);
                        }
                        #[cfg(test)]
                        if conformance::held(&mut *c).await? {
                            return Ok(None);
                        }
                        store::claim(c, slot, &paused).await
                    })
                    .await
                };
                match claimed {
                    Ok(Some(mut job)) => {
                        job.run.data_root = self.db.0.as_ref().clone();
                        if job.finalize {
                            // The sole pump owner serializes these read/check/CAS jobs.
                            // No Worker operation, provider slot or reply is created.
                            let observed = runtime::check(&job, false, &stop).await;
                            if stopping(&stop) {
                                break;
                            }
                            let gate = stop.clone();
                            failed = self
                                .write(async move |c| {
                                    if stopping(&gate) {
                                        return Ok(());
                                    }
                                    store::finalize(c, &job, observed).await
                                })
                                .await
                                .is_err();
                            continue;
                        }
                        let service = self.clone();
                        let cancel = stopped.clone();
                        let host = stop.clone();
                        let owner = self
                            .slots
                            .bind(&job.run.operation_id, permit.ok_or("slot unavailable")?);
                        active.spawn(async move {
                            let _owner = owner;
                            service.execute(job, host, cancel).await
                        });
                        continue;
                    }
                    Ok(None) => {}
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            }
            tokio::select! {
                biased;
                () = git::stopped(stop.clone()) => break,
                result = active.join_next(), if !active.is_empty() => {
                    failed = !matches!(result,Some(Ok(Ok(()))));
                }
                () = tokio::time::sleep(Duration::from_millis(120)) => {}
            }
        }
        local.send_replace(true);
        while let Some(result) = active.join_next().await {
            failed |= !matches!(result, Ok(Ok(())));
        }
        if failed {
            Err("store_unavailable".into())
        } else {
            Ok(())
        }
    }

    async fn execute(
        &self,
        job: store::Job,
        host: git::Stop,
        cancel: git::Stop,
    ) -> sqlx::Result<()> {
        use tracing::Instrument;

        let span = tracing::info_span!("worker_attempt", mission_id = %job.run.build.mission_id,
            build_id = %job.run.build.build_id, attempt_id = %job.run.attempt.attempt_id,
            operation_id = %job.run.operation_id, runtime = %job.run.selection.configuration.agent_id);
        async move {
            tracing::info!(event = "worker_attempt_started");
            let result = self.execute_attempt(job, host, cancel).await;
            if result.is_err() {
                tracing::error!(
                    event = "worker_attempt_store_failed",
                    code = "store_unavailable"
                );
            }
            result
        }
        .instrument(span)
        .await
    }

    async fn execute_attempt(
        &self,
        job: store::Job,
        host: git::Stop,
        cancel: git::Stop,
    ) -> sqlx::Result<()> {
        let mut exit = store::Exit::default();
        let agent_id = job.run.selection.configuration.agent_id.clone();
        let enabled = {
            let mut db = self.db.connect(db::Policy::Worker).await?;
            crate::agents::plan_runtime_enabled(&mut db, &agent_id).await?
        };
        if !enabled {
            exit.error = Some("runtime_unavailable");
        } else if let Err(code) = runtime::check(&job, false, &host).await {
            exit.error = Some(code);
        } else if !stopping(&host) && !stopping(&cancel) {
            let gate = self.native.clone();
            let saved = job.clone();
            let prepared = tokio::task::spawn_blocking(move || gate.prepare(&saved))
                .await
                .unwrap_or(Err("store_unavailable"));
            let saved = job.clone();
            if let Err(code) = prepared {
                // A known scoped binding cannot fall through to a legacy port.
                exit.error = Some(code);
            } else if self
                .write(async move |c| store::begin(c, &saved).await)
                .await?
            {
                exit.native = prepared.ok().flatten();
                if !stopping(&host) && !stopping(&cancel) {
                    self.drive(&job, &host, &cancel, &mut exit).await;
                    // Even if the event channel closed before ReapFailed was
                    // delivered, an unresolved scope must retain the slot.
                    if !matches!(
                        crate::harnesses::worker_scope_proven_empty(
                            &job.run.data_root,
                            &job.run.operation_id,
                        ),
                        Ok(None | Some(true))
                    ) {
                        exit.reap_failed = true;
                    }
                    if let Some(turn) = &exit.native
                        && exit.launched
                        && let Err(code) = self.native.verify(&job, turn, true).await
                    {
                        exit.reap_failed |= code == "reap_unconfirmed";
                        if exit.sent || exit.reap_failed {
                            exit.error = Some(code);
                        } else {
                            exit.error.get_or_insert(code);
                        }
                    }
                    if exit.sent
                        && exit.launched
                        && exit.native.is_some()
                        && exit.error == Some("runtime_cancelled")
                        && !exit.reap_failed
                        && !stopping(&host)
                        && matches!(
                            (self.native.scope)(&job.run.data_root, &job.run.operation_id),
                            Ok(Some(true))
                        )
                    {
                        match runtime::check(&job, true, &host).await {
                            Ok(oid) => exit.stop_boundary = Some(oid),
                            Err(code) => exit.stop_blocker = Some(code),
                        }
                    }
                    if exit.error.is_none()
                        && exit.parked.is_none()
                        && !exit.reap_failed
                        && !stopping(&host)
                        && (!stopping(&cancel) || exit.sent)
                    {
                        match runtime::check(&job, true, &host).await {
                            Ok(oid) => exit.result = Some(oid),
                            Err(code) => exit.error = Some(code),
                        }
                    }
                    if exit.error == Some("runtime_timeout")
                        && exit.sent
                        && exit.launched
                        && exit.native.as_ref().is_some_and(|turn| {
                            native_resume::Gate::timeout_history(&job.run, turn)
                        })
                        && !exit.reap_failed
                        && job.binding.is_none()
                        && job.run.permission_mode
                            == crate::lifecycle_contract::PermissionMode::FullAccess
                        && !stopping(&host)
                        && !stopping(&cancel)
                        && let Ok(oid) = runtime::check(&job, true, &host).await
                    {
                        exit.recovery = Some(oid);
                    }
                }
            } else {
                exit.error = Some("stale_state");
            }
        }
        let (state, code, attempt_updated) = self
            .write(async move |c| {
                exit.interrupted = stopping(&host) || stopping(&cancel);
                store::finish(c, &job, &exit).await
            })
            .await?;
        if let Some(code) = code {
            tracing::warn!(
                event = "worker_attempt_finished",
                state,
                code,
                attempt_updated
            );
        } else {
            tracing::info!(event = "worker_attempt_finished", state, attempt_updated);
        }
        Ok(())
    }
}
