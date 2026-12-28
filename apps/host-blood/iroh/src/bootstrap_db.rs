//! Bootstrap and upgrade the shared SQLite Host database.
//!
//! The caller holds the canonical data-directory lock for the whole call. Reylo
//! owns the schema, checksums, and migration history; this module only runs the
//! pinned embedded migrator under the same connection policy as the Rust Host.

use std::{fs::OpenOptions, io, path::Path, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use reylo::sqlx::{self, sqlite::SqliteConnectOptions};

const MIGRATIONS: reylo::migrate::Migrator = reylo::migrate!();

/// Prepares the Host database at `path` while the caller holds the data lock.
///
/// A fresh path is created privately. Existing managed databases are upgraded
/// to the current embedded Reylo schema, and existing unmanaged or incompatible
/// databases are refused before any schema or journal write.
pub(crate) async fn prepare_database(path: &Path) -> Result<()> {
    ensure_database_file(path)?;
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .context("Could not open the Host schema database")?;
    let (managed, populated): (bool, bool) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='__reylo_migrations'),
                EXISTS(SELECT 1 FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*')",
    )
    .fetch_one(&db)
    .await
    .context("Could not read Host schema catalog")?;
    if !permits_migration(managed, populated) {
        bail!("Host database predates Reylo. Start with a fresh Sakti data directory.");
    }
    let applied = MIGRATIONS
        .run(&db)
        .await
        .map_err(|error| anyhow!("Could not run Host migrations: {error}"))?;
    let status = MIGRATIONS
        .status(&db)
        .await
        .map_err(|error| anyhow!("Could not verify Host migrations: {error}"))?;
    if !status.is_current() {
        bail!("Host database does not match this release: {status}");
    }
    // The Host's concurrent readers and chat publisher share this database.
    // Enable WAL only after verifying ownership and schema, under the Host lock.
    let journal: String = sqlx::query_scalar("PRAGMA journal_mode = WAL")
        .fetch_one(&db)
        .await
        .context("Could not configure the Host SQLite journal")?;
    if !journal.eq_ignore_ascii_case("wal") {
        bail!("Host SQLite database could not enable WAL: {journal}");
    }
    for migration in applied {
        crate::bootstrap_log::event(
            "host_migration_applied",
            vec![(
                "migration",
                serde_json::Value::String(migration.to_string()),
            )],
        );
    }
    db.close().await;
    Ok(())
}

/// Mirrors the translated Blood preflight rule in `bootstrap/admission.blood`.
fn permits_migration(managed: bool, populated: bool) -> bool {
    managed || !populated
}

fn ensure_database_file(path: &Path) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(anyhow!("Could not create Host database file: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
    };

    use super::*;
    use reylo::sqlx::{Connection as _, SqliteConnection};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "sakti-bootstrap-db-{}-{}-{name}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn database(&self) -> PathBuf {
            self.path.join("host.sqlite3")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    async fn open(path: &Path) -> SqliteConnection {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(false)
            .foreign_keys(true);
        SqliteConnection::connect_with(&options).await.unwrap()
    }

    async fn open_fresh(path: &Path) -> SqliteConnection {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .foreign_keys(true);
        SqliteConnection::connect_with(&options).await.unwrap()
    }

    async fn journal_mode(path: &Path) -> String {
        let mut db = open(path).await;
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&mut db)
            .await
            .unwrap();
        db.close().await.unwrap();
        mode
    }

    #[test]
    fn admission_matches_the_translated_blood_rule() {
        assert!(permits_migration(true, true));
        assert!(permits_migration(true, false));
        assert!(permits_migration(false, false));
        assert!(!permits_migration(false, true));
    }

    #[tokio::test]
    async fn fresh_database_is_migrated_and_enables_wal() {
        let temp = TempDir::new("fresh");
        let path = temp.database();
        assert!(!path.exists());

        prepare_database(&path).await.unwrap();

        assert!(path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
        }
        assert_eq!(journal_mode(&path).await.to_ascii_lowercase(), "wal");
        let mut db = open(&path).await;
        let migrations: i64 =
            sqlx::query_scalar("SELECT count(*) FROM __reylo_migrations WHERE name='init.sql'")
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(migrations, 1);
        let current: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM __reylo_migrations
             WHERE name='20261226120000_blood_multi_delivery.sql'",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert_eq!(current, 1);
        let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(integrity.to_ascii_lowercase(), "ok");
        db.close().await.unwrap();
    }

    #[tokio::test]
    async fn reopen_preserves_data_and_history() {
        let temp = TempDir::new("reopen");
        let path = temp.database();
        prepare_database(&path).await.unwrap();

        let mut db = open(&path).await;
        sqlx::raw_sql(
            "INSERT INTO projects(project_id,name,root_path,common_dir)
             VALUES('project-reopen','Reopen','/tmp/reopen','/tmp/reopen/.git');",
        )
        .execute(&mut db)
        .await
        .unwrap();
        let before: i64 = sqlx::query_scalar("SELECT count(*) FROM __reylo_migrations")
            .fetch_one(&mut db)
            .await
            .unwrap();
        db.close().await.unwrap();

        prepare_database(&path).await.unwrap();

        let mut db = open(&path).await;
        let name: String =
            sqlx::query_scalar("SELECT name FROM projects WHERE project_id='project-reopen'")
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(name, "Reopen");
        let after: i64 = sqlx::query_scalar("SELECT count(*) FROM __reylo_migrations")
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(after, before);
        db.close().await.unwrap();
        assert_eq!(journal_mode(&path).await.to_ascii_lowercase(), "wal");
    }

    #[tokio::test]
    async fn legacy_managed_snapshot_upgrades_and_preserves_data() {
        const LEGACY: reylo::migrate::Migrator = reylo::migrate::Migrator::__new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../host/reylo"),
            &[
                (
                    "init.sql",
                    include_str!("../../../host/reylo/migrations/init.sql"),
                ),
                (
                    "20261222162100_seed_host_settings.sql",
                    include_str!(
                        "../../../host/reylo/migrations/20261222162100_seed_host_settings.sql"
                    ),
                ),
                (
                    "20261224095445_dispatch_retries.sql",
                    include_str!(
                        "../../../host/reylo/migrations/20261224095445_dispatch_retries.sql"
                    ),
                ),
            ],
            Some(
                "version: 1\nmigrations:\n  - init.sql 2514482f\n  - 20261222162100_seed_host_settings.sql dc311d54\n  - 20261224095445_dispatch_retries.sql b53cd7bd\n",
            ),
            None,
            "[]",
        );

        let temp = TempDir::new("legacy");
        let path = temp.database();
        let pool = {
            let options = SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true)
                .foreign_keys(true);
            sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(options)
                .await
                .unwrap()
        };
        LEGACY.run(&pool).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO projects(project_id,name,root_path,common_dir)
             VALUES('project-legacy','Legacy','/tmp/legacy','/tmp/legacy/.git');
             INSERT INTO plan_turns(request_id,status,user_text,assistant_text)
             VALUES('request-legacy','completed','Legacy question','Legacy findings');",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;

        prepare_database(&path).await.unwrap();

        let mut db = open(&path).await;
        let project: String =
            sqlx::query_scalar("SELECT name FROM projects WHERE project_id='project-legacy'")
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(project, "Legacy");
        let reply: String = sqlx::query_scalar(
            "SELECT assistant_text FROM plan_turns WHERE request_id='request-legacy'",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert_eq!(reply, "Legacy findings");
        let migrated: bool = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM pragma_table_info('subagent_attempts') WHERE name='final_report'
             )",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert!(migrated);
        let applied: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM __reylo_migrations
             WHERE name='20261226120000_blood_multi_delivery.sql'",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert_eq!(applied, 1);
        db.close().await.unwrap();
        assert_eq!(journal_mode(&path).await.to_ascii_lowercase(), "wal");
    }

    #[tokio::test]
    async fn unmanaged_database_is_refused_without_writes() {
        let temp = TempDir::new("unmanaged");
        let path = temp.database();
        let mut db = open_fresh(&path).await;
        sqlx::raw_sql(
            "PRAGMA user_version=15;
             CREATE TABLE projects(project_id TEXT PRIMARY KEY);
             INSERT INTO projects VALUES('saved-project');",
        )
        .execute(&mut db)
        .await
        .unwrap();
        db.close().await.unwrap();
        let before = fs::read(&path).unwrap();

        let error = prepare_database(&path).await.unwrap_err().to_string();

        assert!(
            error
                .contains("Host database predates Reylo. Start with a fresh Sakti data directory."),
            "{error}"
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(!temp.path.join("host.sqlite3-wal").exists());
        assert!(!temp.path.join("host.sqlite3-shm").exists());
    }

    #[tokio::test]
    async fn drifted_database_is_refused_without_replacing_schema() {
        let temp = TempDir::new("drift");
        let path = temp.database();
        prepare_database(&path).await.unwrap();
        let mut db = open(&path).await;
        sqlx::query("CREATE INDEX manually_added_project_index ON projects(name)")
            .execute(&mut db)
            .await
            .unwrap();
        db.close().await.unwrap();

        let error = prepare_database(&path).await.unwrap_err().to_string();

        assert!(error.contains("Could not run Host migrations"), "{error}");
        let mut db = open(&path).await;
        let index: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sqlite_schema
             WHERE type='index' AND name='manually_added_project_index'",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert_eq!(index, 1);
        db.close().await.unwrap();
    }

    #[tokio::test]
    async fn future_migration_is_refused() {
        let temp = TempDir::new("future");
        let path = temp.database();
        prepare_database(&path).await.unwrap();
        let mut db = open(&path).await;
        sqlx::query(
            "INSERT INTO __reylo_migrations(name,sql,applied_at,fingerprint)
             VALUES('29990101000000_future.sql','SELECT 1;','2999-01-01T00:00:00Z','future')",
        )
        .execute(&mut db)
        .await
        .unwrap();
        db.close().await.unwrap();

        let error = prepare_database(&path).await.unwrap_err().to_string();

        assert!(
            error.contains("Host database does not match this release"),
            "{error}"
        );
    }
}
