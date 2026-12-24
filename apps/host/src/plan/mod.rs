pub(crate) mod codemode;
pub(crate) mod continuity;
mod explore;
pub(crate) mod native;
mod recovery;
mod store;
mod vibe;

use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};

use sakti_protocol::{
    PlanHttpErrorCode as HttpError, PlanSnapshot, PlanTurn, Project,
    ProjectHttpErrorCode as ProjectError, ProjectSnapshot, SubmitPlanTurn,
};
use tokio::{
    sync::{Mutex, mpsc, oneshot, watch},
    task::{JoinHandle, JoinSet},
};

use crate::db::plan as db_target;
use crate::{harnesses, projects::Registration};
use store::{Acceptance, Store};

#[derive(Clone)]
pub(crate) struct Plan {
    store: Store,
    pub(crate) harness: vibe::Harness,
    queue: mpsc::Sender<Command>,
    active: ActiveTurn,
}

type ActiveTurn = std::sync::Arc<Mutex<Option<(String, watch::Sender<bool>)>>>;

enum Command {
    Submit(Submission),
    Recover(
        String,
        db_target::RecoveryTarget,
        oneshot::Sender<Result<serde_json::Value, String>>,
    ),
    Register(
        Registration,
        oneshot::Sender<Result<(bool, Project), ProjectError>>,
    ),
}

struct Submission {
    input: SubmitPlanTurn,
    reply: oneshot::Sender<Result<(bool, PlanTurn), HttpError>>,
}

pub(crate) struct PlanHost {
    pub(crate) plan: Plan,
    pub(crate) harnesses: harnesses::Harnesses,
    pub(crate) stop: watch::Sender<bool>,
    supervisor: JoinHandle<()>,
    // Never unlink the lock file. Hold the open file through supervisor shutdown.
    _lock: File,
}

fn validate_runtime_data_path(path: &std::path::Path) -> Result<(), String> {
    if path.to_str().is_none() {
        return Err("Host data directory must be valid UTF-8 for runtime sessions.".into());
    }
    Ok(())
}

impl PlanHost {
    pub(crate) async fn start(data_dir: PathBuf) -> Result<Self, String> {
        let (lock, root, database) = tokio::task::spawn_blocking(move || {
            validate_runtime_data_path(&data_dir)?;
            private_dir(&data_dir)
                .map_err(|error| format!("Could not create Host data directory: {error}"))?;
            let root = data_dir
                .canonicalize()
                .map_err(|error| format!("Could not resolve Host data directory: {error}"))?;
            validate_runtime_data_path(&root)?;
            let lock = private_file(&root.join("host.lock"))
                .map_err(|error| format!("Could not open Host data lock: {error}"))?;
            lock.try_lock().map_err(|error| {
                format!("Could not exclusively lock Host data directory: {error}")
            })?;
            let database = root.join("host.sqlite3");
            private_file(&database).map_err(|_| "Could not open Plan store file".to_owned())?;
            Ok::<_, String>((lock, root, database))
        })
        .await
        .map_err(|_| "Host data initialization did not finish".to_owned())??;
        crate::db::migrate::prepare(&database).await?;
        let store = Store::initialize(database)
            .await
            .map_err(|_| "Could not initialize Plan store".to_owned())?;
        let (harness, harnesses) = tokio::task::spawn_blocking(move || {
            // The canonical data lock excludes a live predecessor. Reconcile
            // before any probe, session, or Worker can use the provider.
            harnesses::recover_owned_scopes(&root)
                .map_err(|_| "worker_containment_recovery_required".to_owned())?;
            let harnesses = harnesses::open(&root)?;
            let harness = vibe::Harness::new(root, harnesses.run_port())?;
            Ok::<_, String>((harness, harnesses))
        })
        .await
        .map_err(|_| "Host data initialization did not finish".to_owned())??;

        harnesses.preflight_default().await?;
        let (stop, stopping) = watch::channel(false);
        let (queue, submissions) = mpsc::channel(32);
        let active = ActiveTurn::default();
        let supervisor = tokio::spawn(supervise(
            store.clone(),
            harness.clone(),
            submissions,
            stopping,
            active.clone(),
        ));
        Ok(Self {
            plan: Plan {
                store,
                harness,
                queue,
                active,
            },
            harnesses,
            stop,
            supervisor,
            _lock: lock,
        })
    }

    pub(crate) async fn shutdown(self) -> Result<(), String> {
        self.stop.send_replace(true);
        let reaped = self.harnesses.shutdown().await;
        self.supervisor
            .await
            .map_err(|_| "Plan supervisor did not shut down cleanly")?;
        reaped
    }
}

impl Plan {
    pub(crate) async fn permission_preference(
        &self,
        mode: Option<crate::lifecycle_contract::PermissionMode>,
    ) -> Result<crate::lifecycle_contract::PermissionMode, HttpError> {
        use crate::harnesses::toolkits::codemode::approvals::{mode_key, parse_mode};
        use reylo::sqlx;
        let mut db = self
            .store
            .connect()
            .await
            .map_err(|_| HttpError::StoreUnavailable)?;
        let stored: String = if let Some(mode) = mode {
            sqlx::query_scalar(
                "UPDATE captain_identity SET permission_mode=? WHERE singleton=1 RETURNING permission_mode",
            )
            .bind(mode_key(mode))
            .fetch_one(&mut db)
            .await
        } else {
            sqlx::query_scalar("SELECT permission_mode FROM captain_identity WHERE singleton=1")
                .fetch_one(&mut db)
                .await
        }.map_err(|_| HttpError::StoreUnavailable)?;
        parse_mode(&stored).ok_or(HttpError::StoreUnavailable)
    }

    pub(crate) async fn projects(&self) -> Result<ProjectSnapshot, ProjectError> {
        self.store
            .projects()
            .await
            .map_err(|_| ProjectError::StoreUnavailable)
    }

    pub(crate) async fn register(&self, path: String) -> Result<(bool, Project), ProjectError> {
        let registration = crate::projects::resolve(path).await?;
        let (reply, result) = oneshot::channel();
        self.queue
            .send(Command::Register(registration, reply))
            .await
            .map_err(|_| ProjectError::StoreUnavailable)?;
        result.await.map_err(|_| ProjectError::StoreUnavailable)?
    }

    pub(crate) async fn snapshot(&self) -> Result<PlanSnapshot, HttpError> {
        self.store
            .snapshot()
            .await
            .map_err(|_| HttpError::StoreUnavailable)
    }

    /// Reads a single persisted Exploration; the HTTP layer normalizes its UUID.
    pub(crate) async fn exploration(
        &self,
        id: String,
    ) -> Result<Option<sakti_protocol::Exploration>, HttpError> {
        self.store
            .exploration(id)
            .await
            .map_err(|_| HttpError::StoreUnavailable)
    }

    pub(crate) async fn submit(
        &self,
        input: SubmitPlanTurn,
    ) -> Result<(bool, PlanTurn), HttpError> {
        let (reply, result) = oneshot::channel();
        self.queue
            .send(Command::Submit(Submission { input, reply }))
            .await
            .map_err(|_| HttpError::StoreUnavailable)?;
        result.await.map_err(|_| HttpError::StoreUnavailable)?
    }

    pub(crate) async fn stop_turn(&self, id: &str) {
        if let Some((_, cancel)) = self
            .active
            .lock()
            .await
            .as_ref()
            .filter(|(key, _)| key == id)
        {
            cancel.send_replace(true);
        }
    }
}

fn private_dir(path: &Path) -> std::io::Result<()> {
    let mut options = fs::DirBuilder::new();
    options.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        options.mode(0o700);
    }
    options.create(path)
}

fn private_file(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

async fn supervise(
    store: Store,
    harness: vibe::Harness,
    mut submissions: mpsc::Receiver<Command>,
    mut stop: watch::Receiver<bool>,
    active: ActiveTurn,
) {
    let mut turns = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = stop.changed() => {
                if let Some((_, cancel)) = active.lock().await.take() {
                    cancel.send_replace(true);
                }
                break;
            }
            Some(result) = turns.join_next(), if !turns.is_empty() => {
                if result.is_err() {
                    tracing::error!(event = "plan_worker_failed", "Plan worker exited unexpectedly");
                }
            }
            submission = submissions.recv() => {
                let (input, reply) = match submission {
                    None => break,
                    Some(Command::Register(registration, reply)) => {
                        // A disconnected client cannot detach a database write from the lock owner.
                        let result = store.register(registration).await.map_err(|_| ProjectError::StoreUnavailable);
                        if let (Ok((_, project)), Some(warm)) = (&result, harness.warm_index.get()) {
                            warm(project);
                        }
                        let _ = reply.send(result);
                        continue;
                    }
                    Some(Command::Recover(request, target, reply)) => {
                        let result = store.claim_recovery(request, target).await;
                        let result = match result {
                            Ok((receipt, successor)) => {
                                if let Some(turn) = successor {
                                    launch_turn(&mut turns, &active, &harness, &store, turn, stop.clone()).await;
                                }
                                Ok(receipt)
                            }
                            Err(_) => Err("Captain recovery unavailable".into()),
                        };
                        let _ = reply.send(result);
                        continue;
                    }
                    Some(Command::Submit(Submission { input, reply })) => (input, reply),
                };
                // The supervisor owns insertion and dispatch, not the HTTP connection.
                let response = match store.accept(input).await {
                    Ok(Acceptance::New(turn)) => {
                        launch_turn(&mut turns, &active, &harness, &store, turn.clone(), stop.clone()).await;
                        Ok((true, turn))
                    }
                    Ok(Acceptance::Replay(turn)) => Ok((false, turn)),
                    Ok(Acceptance::IdConflict) => Err(HttpError::RequestIdConflict),
                    Ok(Acceptance::Busy) => Err(HttpError::TurnInProgress),
                    Ok(Acceptance::InvalidScope) => Err(HttpError::InvalidRequest),
                    Ok(Acceptance::UnknownProject) => Err(HttpError::UnknownProject),
                    Ok(Acceptance::AgentSelectionUnavailable) => Err(HttpError::AgentSelectionUnavailable),
                    Err(_) => Err(HttpError::StoreUnavailable),
                };
                let _ = reply.send(response);
            }
        }
    }
    drop(submissions);
    while let Some(result) = turns.join_next().await {
        if result.is_err() {
            tracing::error!(
                event = "plan_worker_failed",
                "Plan worker exited unexpectedly"
            );
        }
    }
}

async fn launch_turn(
    turns: &mut JoinSet<()>,
    active: &ActiveTurn,
    harness: &vibe::Harness,
    store: &Store,
    turn: PlanTurn,
    shutdown: watch::Receiver<bool>,
) {
    let (cancel, stop) = watch::channel(*shutdown.borrow());
    *active.lock().await = Some((turn.request_id.clone(), cancel));
    turns.spawn(vibe::run(
        harness.clone(),
        store.clone(),
        turn,
        stop,
        shutdown,
    ));
}
