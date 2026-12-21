//! Advisory-only Worker recovery. Integration owns v14 and starts exactly one
//! audited dispatcher per locked Host data root, joined at shutdown.
mod http;
mod leader;
pub(crate) use leader::{assessment_owner, tools};
mod store;
mod wire;

use crate::{
    builds::git::{self, Stop},
    work_slices::store::Store,
};
use serde::Serialize;
use std::{path::PathBuf, sync::Arc, time::Duration};

pub(crate) use http::router;
pub(crate) use store::inspect;
#[cfg(test)]
#[allow(
    unused_imports,
    reason = "Barrier probes in the standalone service test"
)]
pub(crate) use store::{claim, scan};

pub(crate) const SCHEMA: &str = include_str!("../../../sql/migrations/014-recovery.sql");

#[derive(Clone, Serialize, PartialEq, Eq)]
pub(crate) struct FailureEvidence {
    pub error_code: String,
    pub title: String,
    pub dependencies: Vec<String>,
    pub last_reply: Option<String>,
}

fn stopping(stop: &Stop) -> bool {
    *stop.borrow() || stop.has_changed().is_err()
}

fn storage(error: rusqlite::Error) -> String {
    tracing::warn!(event = "worker_recovery_store_unavailable", code = ?error.sqlite_error_code());
    "worker recovery store unavailable".into()
}

async fn storage_step<T, F>(db: &Store, step: F) -> Result<T, String>
where
    T: Send + 'static,
    F: Fn(&mut rusqlite::Connection) -> rusqlite::Result<T> + Clone + Send + 'static,
{
    // A prepare or merge transaction can outlast one connection's busy timeout.
    // Retry the SQL step alone; a dispatched recovery turn must never be replayed.
    for _ in 0..2 {
        match db.db(step.clone()).await {
            Err(error) if crate::db::contended(&error) => {
                tokio::time::sleep(Duration::from_millis(50)).await
            }
            result => return result.map_err(storage),
        }
    }
    db.db(step).await.map_err(storage)
}

pub(crate) async fn run_pending(
    data_root: PathBuf,
    bind: impl Fn(
        &sakti_runtime_contract::RunRequest,
        String,
        crate::harnesses::toolkits::Submitted,
    ) -> sakti_runtime_contract::RunPort
    + Send
    + Sync
    + 'static,
    stop: Stop,
) -> Result<(), String> {
    let db = Store(Arc::new(data_root.clone()));
    storage_step(&db, store::restart).await?;
    let mut cursor = String::new();
    while !stopping(&stop) {
        let next = storage_step(&db, move |c| store::scan(c, &cursor)).await?;
        let more = next.is_some();
        cursor = next.unwrap_or_default();
        if stopping(&stop) {
            break;
        }
        if let Some(job) = storage_step(&db, store::claim).await? {
            let advice = leader::request(&db, &job, stop.clone(), &bind).await;
            let shutdown = stop.clone();
            let result = Arc::new((job, advice));
            storage_step(&db, move |c| {
                let (job, advice) = result.as_ref();
                let advice = if stopping(&shutdown) {
                    None
                } else {
                    advice.as_ref()
                };
                store::publish(c, job, advice)
            })
            .await?;
        } else if !more {
            tokio::select! {
                _ = git::stopped(stop.clone()) => break,
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
        }
    }
    Ok(())
}
