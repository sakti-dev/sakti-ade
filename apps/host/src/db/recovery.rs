//! Startup recovery ordering and transaction scope.
use std::path::Path;

use reylo::sqlx::{self, Connection as _};

use super::{Policy, activity, codemode, connect_sqlite, dispatch_retry};

pub(crate) async fn recover_services(root: &Path) -> Result<(), String> {
    recover(root)
        .await
        .map_err(|error| format!("Could not recover Host services: {error}"))
}

async fn recover(root: &Path) -> sqlx::Result<()> {
    use super::recovery_queries as queries;

    let mut db = connect_sqlite(&root.join("host.sqlite3"), Policy::ServiceStartup).await?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::raw_sql(concat!(
        include_str!("../missions/lifecycle/startup-recovery.sql"),
        include_str!("../missions/integration/startup-recovery.sql"),
        include_str!("../missions/work_slices/startup-recovery.sql"),
        include_str!("../missions/build/startup-recovery.sql"),
        include_str!("../projects/onboarding/startup-recovery.sql"),
        include_str!("../toolkits/codemode/assessment/startup-recovery.sql"),
        include_str!("../toolkits/leader-startup-recovery.sql"),
        include_str!("../conversations/context/startup-raw-recovery.sql"),
        include_str!("../missions/lifecycle/startup-adjustment-recovery.sql"),
        include_str!("../conversations/context/startup-tool-recovery.sql"),
    ))
    .execute(&mut *tx)
    .await?;
    let ended_ms =
        i64::try_from(activity::now()).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
    queries::interrupt_subagent_runs::Query { ended_ms }
        .run(&mut *tx)
        .await?;

    codemode::bash_output::recover(&mut tx, root).await?;

    // An unfinished pre-dispatch wait keeps its row and its budget, but a restart
    // grants it no dispatch authority; only its own exact resume re-admits it.
    dispatch_retry::park(&mut tx, activity::now()).await?;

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
