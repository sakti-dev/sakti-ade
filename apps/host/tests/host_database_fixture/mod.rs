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

pub(crate) struct HostDatabase {
    root: PathBuf,
}

impl HostDatabase {
    /// Creates the database file, then hands it to the same startup migration the Host runs.
    pub(crate) async fn new() -> Self {
        let root = std::env::temp_dir().join(format!("sakti-host-db-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let fixture = Self { root };
        File::create(fixture.database()).unwrap();
        db::migrate::prepare(&fixture.database()).await.unwrap();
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
