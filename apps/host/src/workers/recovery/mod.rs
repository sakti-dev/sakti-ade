//! Advisory-only Worker recovery. Integration owns v14 and starts exactly one
//! audited dispatcher per locked Host data root, joined at shutdown.
mod http;
mod leader;
pub(crate) use leader::tools;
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

fn storage(_: rusqlite::Error) -> String {
    "worker recovery store unavailable".into()
}

pub(crate) async fn run_pending(
    data_root: PathBuf,
    bind: impl Fn(
        &sakti_runtime_contract::RunRequest,
        crate::harnesses::toolkits::Submitted,
    ) -> sakti_runtime_contract::RunPort
    + Send
    + Sync
    + 'static,
    stop: Stop,
) -> Result<(), String> {
    let db = Store(Arc::new(data_root.clone()));
    db.db(store::restart).await.map_err(storage)?;
    let mut cursor = String::new();
    while !stopping(&stop) {
        let next = db
            .db(move |c| store::scan(c, &cursor))
            .await
            .map_err(storage)?;
        let more = next.is_some();
        cursor = next.unwrap_or_default();
        if stopping(&stop) {
            break;
        }
        if let Some(job) = db.db(store::claim).await.map_err(storage)? {
            let advice = leader::request(&db, &job, stop.clone(), &bind).await;
            let shutdown = stop.clone();
            db.db(move |c| {
                let result = if stopping(&shutdown) { None } else { advice };
                store::publish(c, job, result)
            })
            .await
            .map_err(storage)?;
        } else if !more {
            tokio::select! {
                _ = git::stopped(stop.clone()) => break,
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
        }
    }
    Ok(())
}
