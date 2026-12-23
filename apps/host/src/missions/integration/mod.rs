//! Result integration is a consumer of immutable completions, not a Worker
//! launcher. The Host owns migration, the directory lock and the audit barrier.
mod git;
mod http;
mod leader;
mod store;

use crate::db;
use crate::lifecycle_contract::RequestId;
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_runtime_contract::RunFailure;
use std::{future::Future, path::PathBuf, pin::Pin, sync::Arc, time::Duration};
use tokio::{sync::Mutex, task::JoinSet};
use uuid::Uuid;

use crate::builds::git::{Stop, stopped};
pub(crate) use http::router;
pub(crate) use leader::Notice;

type Delivery = Pin<Box<dyn Future<Output = Result<(), RunFailure>> + Send>>;
pub(crate) type LeaderPort = Arc<dyn Fn(Notice, Stop) -> Delivery + Send + Sync>;

#[derive(Debug)]
enum Error {
    Invalid,
    MissingMission,
    MissingAttempt,
    Stale,
    Conflict,
    Storage,
}

impl From<sqlx::Error> for Error {
    fn from(_: sqlx::Error) -> Self {
        Self::Storage
    }
}

type Res<T> = Result<T, Error>;
type Write<'a, T> = Pin<Box<dyn Future<Output = Res<T>> + Send + 'a>>;

fn valid(s: &str) -> bool {
    Uuid::try_parse(s).is_ok_and(|id| {
        id.get_variant() == uuid::Variant::RFC4122
            && id.get_version_num() == 4
            && id.to_string() == s
    })
}

fn stopping(stop: &Stop) -> bool {
    *stop.borrow() || stop.has_changed().is_err()
}

type MissionLock = Arc<dyn Fn(&str) -> Arc<Mutex<()>> + Send + Sync>;

#[derive(Clone)]
pub(crate) struct Service {
    root: PathBuf,
    leader: LeaderPort,
    mission_lock: Option<MissionLock>,
    owner: Arc<Mutex<()>>,
    probes: Arc<tokio::sync::Semaphore>,
    probe_stop: tokio::sync::watch::Sender<bool>,
}

/// Once per locked Host, after marking interrupted Missions resume_required.
/// Neither recovery nor a Resume hook starts work synchronously.
pub(crate) async fn open(root: PathBuf, leader: LeaderPort) -> Result<Service, String> {
    let root = tokio::fs::canonicalize(root)
        .await
        .map_err(|_| "store_unavailable")?;
    db::write_sqlite(
        &root.join("host.sqlite3"),
        db::Policy::Delivery,
        async |db| {
            sqlx::raw_sql(
                "UPDATE wi_delivery SET state='uncertain',reason='host_interrupted'
               WHERE state='dispatching';
             UPDATE wi_operations SET state='recovering' WHERE state='applying';
             UPDATE wi_operations SET state='needs_attention',error_code='host_interrupted'
               WHERE state='checking';",
            )
            .execute(db)
            .await?;
            Ok(())
        },
    )
    .await
    .map_err(|_| "store_unavailable")?;
    Ok(Service {
        root,
        leader,
        mission_lock: None,
        owner: Arc::default(),
        probes: Arc::new(tokio::sync::Semaphore::new(4)),
        probe_stop: tokio::sync::watch::channel(false).0,
    })
}

impl Service {
    #[allow(
        dead_code,
        reason = "Production shares its Mission lock with Leader turns"
    )]
    pub(crate) fn with_mission_lock(
        mut self,
        lock: impl Fn(&str) -> Arc<Mutex<()>> + Send + Sync + 'static,
    ) -> Self {
        self.mission_lock = Some(Arc::new(lock));
        self
    }
    async fn read<T>(&self, query: impl AsyncFnOnce(&mut SqliteConnection) -> Res<T>) -> Res<T> {
        let mut db =
            db::connect_sqlite(&self.root.join("host.sqlite3"), db::Policy::Observation).await?;
        let mut tx = db.begin().await?;
        let result = query(&mut tx).await?;
        tx.commit().await?;
        Ok(result)
    }

    async fn write<T: Send + 'static>(
        &self,
        action: impl for<'a> FnOnce(&'a mut SqliteConnection) -> Write<'a, T> + Send + 'static,
    ) -> Res<T> {
        let file = self.root.join("host.sqlite3");
        tokio::spawn(async move {
            db::write_sqlite_with(&file, db::Policy::Delivery, async |db| action(db).await).await
        })
        .await
        .map_err(|_| Error::Storage)?
    }

    pub(crate) async fn resume(
        &self,
        mission_id: String,
        request: RequestId,
    ) -> Result<(), String> {
        if !valid(&mission_id) || !valid(&request.request_id) {
            return Err("invalid_request".into());
        }
        self.write(move |db| {
            Box::pin(async move { store::resume(db, &mission_id, &request.request_id).await })
        })
        .await
        .map_err(|e| e.code().into())
    }

    async fn integrate(&self, mut job: store::Job, stop: Stop) -> Res<()> {
        let _guard = match &self.mission_lock {
            Some(lock) => Some(lock(&job.evidence.build.key.mission_id).lock_owned().await),
            None => None,
        };
        if !job.recovery {
            let plan = match git::prepare(&self.root, &job, &stop).await {
                Ok(plan) => plan,
                Err(failure) => {
                    if stopping(&stop) {
                        return Ok(());
                    }
                    return self
                        .write(move |db| {
                            Box::pin(async move { store::block(db, &job, failure).await })
                        })
                        .await;
                }
            };
            if stopping(&stop) {
                return Ok(());
            }
            job.plan = Some(plan);
            let check = job.clone();
            if !self
                .write(move |db| Box::pin(async move { store::intent(db, &check).await }))
                .await?
            {
                return Ok(());
            }
            // Even a failed command can leave a committed ref. Only the same
            // proof used at startup may publish the receipt.
            let _ = git::apply(self, &job, &stop).await;
        }
        if stopping(&stop) {
            return Ok(());
        }
        let proven = git::prove(&self.root, &job, &stop).await.is_ok();
        if stopping(&stop) {
            return Ok(());
        }
        self.write(move |db| Box::pin(async move { store::finish(db, &job, proven).await }))
            .await
    }

    /// The SQLite partial unique index is the project lock, across all lanes.
    /// Never cancel a child by dropping it: notify, then await the reaping port.
    pub(crate) async fn run_pending(&self, stop: Stop) -> Result<(), String> {
        let _owner = self
            .owner
            .try_lock()
            .map_err(|_| "integration_in_progress")?;
        let mut tasks = JoinSet::new();
        let mut delivering = false;
        let mut failed = false;
        let file = self.root.join("host.sqlite3");
        while !failed && !stopping(&stop) {
            if !delivering {
                match db::write_sqlite_with(&file, db::Policy::Delivery, leader::claim).await {
                    Ok(Some(notice)) => {
                        let service = self.clone();
                        let signal = stop.clone();
                        delivering = true;
                        tasks.spawn(async move { (true, service.deliver(notice, signal).await) });
                    }
                    Ok(None) => {}
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            }
            while tasks.len() < 4 + usize::from(delivering) && !stopping(&stop) {
                match db::write_sqlite_with(&file, db::Policy::Delivery, store::claim).await {
                    Ok(Some(job)) => {
                        let service = self.clone();
                        let signal = stop.clone();
                        tasks.spawn(async move { (false, service.integrate(job, signal).await) });
                    }
                    Ok(None) => break,
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            }
            tokio::select! {
                () = stopped(stop.clone()) => break,
                _ = tokio::time::sleep(Duration::from_millis(150)) => {},
                next = tasks.join_next(), if !tasks.is_empty() => match next {
                    Some(Ok((was_notice, Ok(())))) => delivering &= !was_notice,
                    _ => failed = true,
                },
            }
        }
        // HTTP preflights are bounded but can outlive the client connection.
        // Cancel them and wait for their Build Git runner to finish reaping.
        self.probe_stop.send_replace(true);
        let _drained = self.probes.acquire_many(4).await;
        while let Some(result) = tasks.join_next().await {
            failed |= !matches!(result, Ok((_, Ok(()))));
        }
        if failed {
            Err("store_unavailable".into())
        } else {
            Ok(())
        }
    }
}
