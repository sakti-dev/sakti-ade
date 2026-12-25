//! Explicit Build authorization and recoverable, non-executing Git worktree preparation.

mod approval;
pub(crate) mod directory;
mod documents;
pub(crate) mod early;
pub(crate) mod freeze;
pub(crate) mod git;
#[path = "../work_slices/graph.rs"]
pub(crate) mod graph;
mod http;
#[cfg_attr(
    test,
    allow(dead_code, reason = "Mounted separately by standalone Build tests")
)]
pub(crate) mod leader_graph;
#[allow(
    unused_imports,
    reason = "The Leader launch binding calls this once it stages handoffs"
)]
pub(crate) use leader_graph::authorize as authorize_launch;
pub(crate) mod prepare;
#[cfg_attr(
    test,
    allow(dead_code, reason = "Standalone tests mount subsets of the Host")
)]
pub(crate) mod recovery;
#[cfg_attr(
    test,
    allow(dead_code, reason = "Standalone tests mount subsets of the Host")
)]
#[path = "../reference_delivery.rs"]
pub(crate) mod reference_delivery;
mod selection;
/// Single Builder projection for approved Sequential launches. Callers reach it
/// from `leader_graph::plan`; no other Build path may start a Sequential Build.
#[allow(
    dead_code,
    reason = "leader_graph projects Sequential launches through this module"
)]
pub(crate) mod sequential;
mod store;

use std::{
    collections::HashMap,
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Weak},
};

use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_protocol::{
    BuildConflict, BuildPreparation, Mission, SpecificationConflict, SpecificationRevision,
};
use tokio::sync::{Mutex, Notify, watch};

pub(crate) use http::router;
type WriteFuture<'a, T> = Pin<Box<dyn Future<Output = Res<T>> + Send + 'a>>;
pub(crate) type PortFuture<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;
type Lookup<T> = Arc<dyn Fn(String) -> PortFuture<T> + Send + Sync>;
type ApprovedRevision =
    Arc<dyn Fn(String, u32) -> PortFuture<Option<SpecificationRevision>> + Send + Sync>;

/// Callbacks resolve Host-owned Mission and Project identity, never caller-supplied paths.
#[derive(Clone)]
pub(crate) struct Ports {
    pub(crate) mission: Lookup<Mission>,
    pub(crate) approved_spec: ApprovedRevision,
    pub(crate) project_location: Lookup<PathBuf>,
}

type ReserveGraph = for<'a> fn(
    &'a mut SqliteConnection,
    &'a str,
    &'a str,
) -> Pin<Box<dyn Future<Output = sqlx::Result<()>> + Send + 'a>>;
#[derive(Clone)]
pub(crate) struct Builds {
    pub(crate) data: Arc<PathBuf>,
    pub(crate) ports: Ports,
    pub(crate) audited: watch::Sender<bool>,
    wake: Arc<Notify>,
    locks: Arc<std::sync::Mutex<HashMap<String, Weak<Mutex<()>>>>>,
    pub(crate) graph_reservation: Arc<std::sync::OnceLock<ReserveGraph>>,
    pub(crate) warm_indexes: Arc<std::sync::OnceLock<WarmIndexes>>,
    worker: Arc<Mutex<()>>,
    #[cfg(test)]
    pub(crate) inject: Arc<std::sync::Mutex<Option<&'static str>>>,
}

pub(crate) type WarmIndexes = Arc<dyn Fn(String, PathBuf) + Send + Sync>;

#[derive(Debug)]
enum Error {
    Code(&'static str),
    Bases(Box<BuildConflict>),
    Spec(Box<SpecificationConflict>),
}

type Res<T> = Result<T, Error>;
const DB: Error = Error::Code("store_unavailable");
const INVALID: Error = Error::Code("invalid_request");

impl From<sqlx::Error> for Error {
    fn from(_: sqlx::Error) -> Self {
        DB
    }
}

impl Error {
    fn callback(code: String) -> Self {
        match code.as_str() {
            "mission_not_found" => Self::Code("mission_not_found"),
            "base_unavailable" => Self::Code("base_unavailable"),
            "project_unavailable" | "unknown_project" => Self::Code("project_unavailable"),
            "specification_not_approved" => Self::Code("specification_not_approved"),
            _ => DB,
        }
    }
}

fn id(s: &str) -> Res<String> {
    let uuid = uuid::Uuid::try_parse(s).map_err(|_| INVALID)?;
    if s.len() != 36 || uuid.get_version_num() != 4 || uuid.get_variant() != uuid::Variant::RFC4122
    {
        return Err(INVALID);
    }
    Ok(uuid.to_string())
}

/// Open after schema 7 migration, under the integration owner's exclusive Host process lock.
pub(crate) async fn open(data_dir: &Path, ports: Ports) -> Result<Builds, String> {
    let data = data_dir.canonicalize().map_err(|_| "store_unavailable")?;
    let mut db = store::connect_sqlx(&data)
        .await
        .map_err(|_| "store_unavailable")?;
    // Untouched authorizations can dispatch. Once any member started, recovery requires Retry.
    sqlx::query(
        "UPDATE build_authorizations SET state='interrupted',error='host_interrupted'
         WHERE state='preparing' AND EXISTS (
             SELECT 1 FROM build_members m
             WHERE m.build_id=build_authorizations.build_id AND m.state!='pending'
         )",
    )
    .execute(&mut db)
    .await
    .map_err(|_| "store_unavailable")?;
    Ok(Builds {
        data: Arc::new(data),
        ports,
        audited: watch::Sender::new(false),
        wake: Arc::new(Notify::new()),
        locks: Arc::default(),
        graph_reservation: Arc::default(),
        warm_indexes: Arc::default(),
        worker: Arc::new(Mutex::new(())),
        #[cfg(test)]
        inject: Arc::default(),
    })
}

impl Builds {
    pub(crate) fn merge_lock(&self, mission: &str) -> Arc<Mutex<()>> {
        let mut locks = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        locks.retain(|_, weak| weak.strong_count() > 0);
        let slot = locks.entry(mission.to_owned()).or_default();
        if let Some(lock) = slot.upgrade() {
            return lock;
        }
        let lock = Arc::new(Mutex::new(()));
        *slot = Arc::downgrade(&lock);
        lock
    }

    pub(crate) fn preparation_wake(&self) -> Arc<Notify> {
        self.wake.clone()
    }
    /// Read one SQLite snapshot without invoking Git or waiting for the worker.
    pub(crate) async fn current(
        &self,
        mission_id: String,
    ) -> Result<Option<BuildPreparation>, String> {
        let mid = id(&mission_id).map_err(|_| "invalid_request")?;
        let mut db = store::connect_sqlx(&self.data)
            .await
            .map_err(|_| "store_unavailable")?;
        let mut tx = db.begin().await.map_err(|_| "store_unavailable")?;
        store::current(&mut tx, &mid)
            .await
            .map_err(|_| "store_unavailable".into())
    }
}
