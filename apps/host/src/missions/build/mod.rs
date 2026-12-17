//! Explicit Build authorization and recoverable, non-executing Git worktree preparation.

mod approval;
// The standalone Verify and Merge suites both mount Build, not the Host
// root. Expose the same private SQLite setup to their stores during tests.
#[cfg(test)]
#[allow(
    dead_code,
    reason = "Standalone crates use only a subset of Host policies"
)]
#[path = "../../db/shared.rs"]
pub(crate) mod db;
pub(crate) mod directory;
pub(crate) mod git;
mod http;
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
mod store;

use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
};

use sakti_protocol::{
    BuildConflict, BuildPreparation, Mission, SpecificationConflict, SpecificationRevision,
};
use tokio::sync::{Mutex, Notify, watch};

pub(crate) use http::router;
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

#[derive(Clone)]
pub(crate) struct Builds {
    pub(crate) data: Arc<PathBuf>,
    pub(crate) ports: Ports,
    pub(crate) audited: watch::Sender<bool>,
    wake: Arc<Notify>,
    worker: Arc<Mutex<()>>,
    #[cfg(test)]
    pub(crate) inject: Arc<std::sync::Mutex<Option<&'static str>>>,
}

#[derive(Debug)]
enum Error {
    Code(&'static str),
    Bases(Box<BuildConflict>),
    Spec(Box<SpecificationConflict>),
}

type Res<T> = Result<T, Error>;
const DB: Error = Error::Code("store_unavailable");
const INVALID: Error = Error::Code("invalid_request");

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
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
pub(crate) fn open(data_dir: &Path, ports: Ports) -> Result<Builds, String> {
    let data = data_dir.canonicalize().map_err(|_| "store_unavailable")?;
    let db = store::connect(&data).map_err(|_| "store_unavailable")?;
    // Untouched authorizations can dispatch. Once any member started, recovery requires Retry.
    db.execute(
        "UPDATE build_authorizations SET state='interrupted',error='host_interrupted'
         WHERE state='preparing' AND EXISTS (
             SELECT 1 FROM build_members m
             WHERE m.build_id=build_authorizations.build_id AND m.state!='pending'
         )",
        [],
    )
    .map_err(|_| "store_unavailable")?;
    Ok(Builds {
        data: Arc::new(data),
        ports,
        audited: watch::Sender::new(false),
        wake: Arc::new(Notify::new()),
        worker: Arc::new(Mutex::new(())),
        #[cfg(test)]
        inject: Arc::default(),
    })
}

impl Builds {
    pub(crate) fn preparation_wake(&self) -> Arc<Notify> {
        self.wake.clone()
    }
    /// Read one SQLite snapshot without invoking Git or waiting for the worker.
    pub(crate) async fn current(
        &self,
        mission_id: String,
    ) -> Result<Option<BuildPreparation>, String> {
        let mid = id(&mission_id).map_err(|_| "invalid_request")?;
        self.db(move |db| {
            let tx = db.transaction()?;
            store::current(&tx, &mid)
        })
        .await
        .map_err(|_| "store_unavailable".into())
    }
}
