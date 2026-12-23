//! SQLite connection policies and startup recovery.
use std::path::Path;

use reylo::sqlx::{self, Connection as _};

use self::codemode::bash_output::{RecoveryAction, RecoveryReceipt};

#[rustfmt::skip]
#[allow(dead_code, reason = "Reylo generates additional query methods")]
#[allow(clippy::clone_on_copy, reason = "Reylo 0.13 clones borrowed query parameters")]
mod recovery_queries;

// The standalone Verify and Merge crates mount Build, not the Host root.
// In test builds this is the same source mounted by that shared dependency.
#[cfg(not(test))]
mod shared;
#[cfg(test)]
use crate::builds::db as shared;
pub(crate) use shared::{
    Policy, activity, codemode, connect_plan_or_agents, connect_sqlite, conversation_context,
    migrate, mission_permissions, plan, write_sqlite, write_sqlite_with,
};

pub(crate) async fn recover_services(root: &Path) -> Result<(), String> {
    recover(root)
        .await
        .map_err(|error| format!("Could not recover Host services: {error}"))
}

async fn recover(root: &Path) -> sqlx::Result<()> {
    use recovery_queries as queries;

    let mut db = connect_sqlite(&root.join("host.sqlite3"), Policy::ServiceStartup).await?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::raw_sql(include_str!("recovery.sql"))
        .execute(&mut *tx)
        .await?;
    let ended_ms =
        i64::try_from(activity::now()).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
    queries::interrupt_subagent_runs::Query { ended_ms }
        .run(&mut *tx)
        .await?;

    let stored = queries::list_bash_receipts::Query
        .run(&mut *tx)
        .await?
        .into_iter()
        .map(|row| RecoveryReceipt {
            id: row.id,
            state: row.state,
            file_identity: row.file_identity,
        })
        .collect();
    let root = root.to_owned();
    let actions =
        tokio::task::spawn_blocking(move || codemode::bash_output::recover_files(&root, stored))
            .await
            .map_err(std::io::Error::other)??;
    for action in actions {
        match action {
            RecoveryAction::Delete(id) => {
                queries::delete_bash_receipt::Query { id: &id }
                    .run(&mut *tx)
                    .await?;
            }
            RecoveryAction::Interrupt { id, len, ended_ms } => {
                queries::interrupt_bash_receipt::Query {
                    id: &id,
                    total_bytes: len,
                    ended_ms,
                }
                .run(&mut *tx)
                .await?;
            }
        }
    }
    let ended_ms =
        i64::try_from(activity::now()).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
    queries::interrupt_script_runs::Query { ended_ms }
        .run(&mut *tx)
        .await?;
    queries::interrupt_pending_approvals::Query {
        resolved_ms: ended_ms,
    }
    .run(&mut *tx)
    .await?;
    tx.commit().await
}
