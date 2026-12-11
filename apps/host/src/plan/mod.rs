mod store;
mod vibe;

use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};

use sakti_protocol::{PlanHttpErrorCode as HttpError, PlanSnapshot, PlanTurn, SubmitPlanTurn};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::{JoinHandle, JoinSet},
};

use store::{Acceptance, Store};

#[derive(Clone)]
pub(crate) struct Plan {
    store: Store,
    queue: mpsc::Sender<Submission>,
}

struct Submission {
    input: SubmitPlanTurn,
    reply: oneshot::Sender<Result<(bool, PlanTurn), HttpError>>,
}

pub(crate) struct PlanHost {
    pub(crate) plan: Plan,
    pub(crate) stop: watch::Sender<bool>,
    supervisor: JoinHandle<()>,
    // Never unlink the lock file. Hold the open file through supervisor shutdown.
    _lock: File,
}

impl PlanHost {
    pub(crate) async fn start(data_dir: PathBuf) -> Result<Self, String> {
        let (lock, store, harness) = tokio::task::spawn_blocking(move || {
            private_dir(&data_dir)
                .map_err(|error| format!("Could not create Host data directory: {error}"))?;
            let root = data_dir
                .canonicalize()
                .map_err(|error| format!("Could not resolve Host data directory: {error}"))?;
            let lock = private_file(&root.join("host.lock"))
                .map_err(|error| format!("Could not open Host data lock: {error}"))?;
            lock.try_lock().map_err(|error| {
                format!("Could not exclusively lock Host data directory: {error}")
            })?;
            let harness = vibe::Harness::new(&root)?;
            let database = root.join("host.sqlite3");
            private_file(&database).map_err(|_| "Could not open Plan store file".to_owned())?;
            let store = Store::initialize(database)
                .map_err(|_| "Could not initialize Plan store".to_owned())?;
            Ok::<_, String>((lock, store, harness))
        })
        .await
        .map_err(|_| "Host data initialization did not finish".to_owned())??;

        let (stop, stopping) = watch::channel(false);
        let (queue, submissions) = mpsc::channel(32);
        let supervisor = tokio::spawn(supervise(store.clone(), harness, submissions, stopping));
        Ok(Self {
            plan: Plan { store, queue },
            stop,
            supervisor,
            _lock: lock,
        })
    }

    pub(crate) async fn shutdown(self) -> Result<(), String> {
        self.stop.send_replace(true);
        self.supervisor
            .await
            .map_err(|_| "Plan supervisor did not shut down cleanly".into())
    }
}

impl Plan {
    pub(crate) async fn snapshot(&self) -> Result<PlanSnapshot, HttpError> {
        self.store
            .snapshot()
            .await
            .map_err(|_| HttpError::StoreUnavailable)
    }

    pub(crate) async fn submit(
        &self,
        input: SubmitPlanTurn,
    ) -> Result<(bool, PlanTurn), HttpError> {
        let (reply, result) = oneshot::channel();
        self.queue
            .send(Submission { input, reply })
            .await
            .map_err(|_| HttpError::StoreUnavailable)?;
        result.await.map_err(|_| HttpError::StoreUnavailable)?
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
    mut submissions: mpsc::Receiver<Submission>,
    mut stop: watch::Receiver<bool>,
) {
    let mut turns = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = stop.changed() => break,
            Some(result) = turns.join_next(), if !turns.is_empty() => {
                if result.is_err() {
                    tracing::error!(event = "plan_worker_failed", "Plan worker exited unexpectedly");
                }
            }
            submission = submissions.recv() => {
                let Some(Submission { input, reply }) = submission else { break };
                // The supervisor owns insertion and dispatch, not the HTTP connection.
                let response = match store.accept(input).await {
                    Ok(Acceptance::New(turn)) => {
                        turns.spawn(vibe::run(harness.clone(), store.clone(), turn.clone(), stop.clone()));
                        Ok((true, turn))
                    }
                    Ok(Acceptance::Replay(turn)) => Ok((false, turn)),
                    Ok(Acceptance::IdConflict) => Err(HttpError::RequestIdConflict),
                    Ok(Acceptance::Busy) => Err(HttpError::TurnInProgress),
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
