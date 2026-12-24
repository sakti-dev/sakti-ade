//! Disposable Host data directory initialized by the embedded production Reylo migrations.
//! No Host or provider process is started, and no real Sakti data directory is touched.
//!
//! The fixture owns the Host connection policy under `db` so a test binary can mount
//! `#[path]`-included service modules that resolve `crate::db`, and re-exports it for them.
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

use reylo::sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use uuid::Uuid;

#[allow(
    dead_code,
    reason = "Standalone service uses one Host connection policy"
)]
#[path = "../../src/db/shared.rs"]
pub(crate) mod db;

/// Creates the database file and applies the embedded Host migrations.
pub(crate) async fn migrate(root: &Path) {
    let path = root.join("host.sqlite3");
    File::create_new(&path).unwrap();
    db::migrate::prepare(&path).await.unwrap();
    sqlx_captain_identity(&path).await;
}

async fn sqlx_captain_identity(path: &Path) {
    // The Captain normally provisions its durable identity after migration.
    let mut conn = db::connect_sqlite(path, db::Policy::PlanOrAgents)
        .await
        .unwrap();
    reylo::sqlx::query(
        "INSERT OR IGNORE INTO captain_identity (singleton,mission_id) VALUES (1,?)",
    )
    .bind(Uuid::new_v4().to_string())
    .execute(&mut conn)
    .await
    .unwrap();
}

#[allow(
    dead_code,
    reason = "Some standalone tests supply their own temporary root"
)]
pub(crate) struct HostDatabase {
    root: PathBuf,
}

#[allow(
    dead_code,
    reason = "Some standalone tests supply their own temporary root"
)]
impl HostDatabase {
    /// Creates the database file, then hands it to the same startup migration the Host runs.
    pub(crate) async fn new() -> Self {
        let root = std::env::temp_dir().join(format!("sakti-host-db-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let fixture = Self { root };
        migrate(fixture.root()).await;
        fixture
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    fn database(&self) -> PathBuf {
        self.root.join("host.sqlite3")
    }

    pub(crate) async fn pool(&self) -> SqlitePool {
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(self.database())
                    .create_if_missing(false)
                    .foreign_keys(true),
            )
            .await
            .unwrap()
    }
}

impl Drop for HostDatabase {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
