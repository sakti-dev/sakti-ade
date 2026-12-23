//! Embedded Reylo migrations for the Host database.
use std::{path::Path, time::Duration};

use reylo::sqlx::{self, sqlite::SqliteConnectOptions};

const MIGRATIONS: reylo::migrate::Migrator = reylo::migrate!();

/// The Host holds its data-directory lock throughout this call.
pub(crate) async fn prepare(path: &Path) -> Result<(), String> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .map_err(|error| format!("Could not open the Host schema database: {error}"))?;
    let (managed, populated): (bool, bool) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='__reylo_migrations'),
                EXISTS(SELECT 1 FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*')",
    )
    .fetch_one(&db)
    .await
    .map_err(|error| format!("Could not read Host schema catalog: {error}"))?;
    if !managed && populated {
        return Err(
            "Host database predates Reylo. Start with a fresh Sakti data directory.".into(),
        );
    }
    let applied = MIGRATIONS
        .run(&db)
        .await
        .map_err(|error| format!("Could not run Host migrations: {error}"))?;
    let status = MIGRATIONS
        .status(&db)
        .await
        .map_err(|error| format!("Could not verify Host migrations: {error}"))?;
    if !status.is_current() {
        return Err(format!(
            "Host database does not match this release: {status}"
        ));
    }
    // The Host's concurrent readers and chat publisher share this database.
    // Enable WAL only after verifying ownership and schema, under the Host lock.
    let journal: String = sqlx::query_scalar("PRAGMA journal_mode = WAL")
        .fetch_one(&db)
        .await
        .map_err(|error| format!("Could not configure the Host SQLite journal: {error}"))?;
    if !journal.eq_ignore_ascii_case("wal") {
        return Err(format!(
            "Host SQLite database could not enable WAL: {journal}"
        ));
    }
    for migration in applied {
        tracing::info!(event = "host_migration_applied", %migration);
    }
    Ok(())
}
