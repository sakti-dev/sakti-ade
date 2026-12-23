//! Advisory-only Worker recovery. Integration owns v14 and starts exactly one
//! audited dispatcher per locked Host data root, joined at shutdown.
mod http;
mod leader;
pub(crate) use leader::{assessment_owner, tools};
mod store;
mod wire;

use crate::{
    builds::git::{self, Stop},
    db,
    work_slices::store::Store,
};
use reylo::sqlx::{self, SqliteConnection};
use serde::Serialize;
use std::{path::PathBuf, sync::Arc, time::Duration};

pub(crate) use http::router;
#[cfg(test)]
#[allow(
    unused_imports,
    reason = "Barrier probes in the standalone service test"
)]
pub(crate) use store::{claim_sqlx, inspect_sqlx, scan_sqlx};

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

fn contended(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(|e| e.code())
        .and_then(|code| code.parse::<i32>().ok())
        .is_some_and(|code| matches!(code & 0xff, 5 | 6))
}

fn storage(error: sqlx::Error) -> String {
    let code = error.as_database_error().and_then(|e| e.code());
    tracing::warn!(event = "worker_recovery_store_unavailable", code = ?code);
    "worker recovery store unavailable".into()
}

async fn storage_step<T>(
    db: &Store,
    step: impl for<'a> Fn(
        &'a mut SqliteConnection,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = sqlx::Result<T>> + Send + 'a>,
    >,
) -> Result<T, String> {
    // A prepare or merge transaction can outlast one connection's busy timeout.
    // Retry the SQL step alone; a dispatched recovery turn must never be replayed.
    for _ in 0..2 {
        let mut conn = match db.connect(db::Policy::Worker).await {
            Ok(conn) => conn,
            Err(error) if contended(&error) => {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
            Err(error) => return Err(storage(error)),
        };
        match step(&mut conn).await {
            Err(error) if contended(&error) => {
                drop(conn);
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            result => return result.map_err(storage),
        }
    }
    let mut conn = db.connect(db::Policy::Worker).await.map_err(storage)?;
    step(&mut conn).await.map_err(storage)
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
    storage_step(&db, |c| Box::pin(store::restart_sqlx(c))).await?;
    let mut cursor = String::new();
    while !stopping(&stop) {
        let next = storage_step(&db, |c| {
            let cursor = cursor.clone();
            Box::pin(async move { store::scan_sqlx(c, &cursor).await })
        })
        .await?;
        let more = next.is_some();
        cursor = next.unwrap_or_default();
        if stopping(&stop) {
            break;
        }
        if let Some(job) = storage_step(&db, |c| Box::pin(store::claim_sqlx(c))).await? {
            let advice = leader::request(&db, &job, stop.clone(), &bind).await;
            storage_step(&db, |c| {
                let advice = if stopping(&stop) {
                    None
                } else {
                    advice.clone()
                };
                let job = job.clone();
                Box::pin(async move { store::publish_sqlx(c, &job, advice.as_ref()).await })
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
