//! Disposable data directories and an offline provider probe for Host startup.
use std::{
    env,
    ffi::OsStr,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    net::SocketAddr,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::PathBuf,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

use reylo::sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
use serde_json::Value;
use tokio::time::sleep;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(25);

pub struct Case {
    root: PathBuf,
    data: PathBuf,
}

impl Case {
    pub fn empty() -> Self {
        Self::with_data_name("data")
    }

    pub fn with_data_name(name: impl AsRef<OsStr>) -> Self {
        let root = env::temp_dir().join(format!("sakti-migrations-{}", Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let data = root.join(std::path::Path::new(name.as_ref()));
        fs::create_dir(&data).unwrap();
        File::create_new(data.join("host.sqlite3")).unwrap();

        // Only this offline probe and its interpreter are available to the Host.
        let python = env::split_paths(&env::var_os("PATH").unwrap())
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("python3"))
            .find(|path| path.is_file())
            .expect("python3 needed for the local ACP probe");
        symlink(python, root.join("python3")).unwrap();
        let peer = root.join("probe");
        fs::write(&peer, include_str!("peer.py")).unwrap();
        fs::set_permissions(peer, fs::Permissions::from_mode(0o700)).unwrap();
        Self { root, data }
    }

    pub async fn db(&self) -> SqliteConnection {
        let options = SqliteConnectOptions::new().filename(self.data.join("host.sqlite3"));
        SqliteConnection::connect_with(&options).await.unwrap()
    }

    pub async fn before_subagent_final_report(&self) {
        // Start from the actual release prefix so later migrations can be
        // added without changing this upgrade fixture.
        const MIGRATOR: reylo::migrate::Migrator = reylo::migrate::Migrator::__new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/reylo"),
            &[
                ("init.sql", include_str!("../../reylo/migrations/init.sql")),
                (
                    "20261222162100_seed_host_settings.sql",
                    include_str!("../../reylo/migrations/20261222162100_seed_host_settings.sql"),
                ),
                (
                    "20261224095445_dispatch_retries.sql",
                    include_str!("../../reylo/migrations/20261224095445_dispatch_retries.sql"),
                ),
            ],
            Some(
                "version: 1\nmigrations:\n  - init.sql 2514482f\n  - 20261222162100_seed_host_settings.sql dc311d54\n  - 20261224095445_dispatch_retries.sql b53cd7bd\n",
            ),
            None,
            "[]",
        );
        let pool = reylo::sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(SqliteConnectOptions::new().filename(self.data.join("host.sqlite3")))
            .await
            .unwrap();
        MIGRATOR.run(&pool).await.unwrap();
        pool.close().await;
    }

    pub fn database_bytes(&self) -> Vec<u8> {
        fs::read(self.data.join("host.sqlite3")).unwrap()
    }

    pub fn launch(&self) -> Host {
        let log = self.root.join("host.stderr");
        let calls = self.data.join("calls");
        File::create(&calls).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_sakti-host"))
            .env_clear()
            .envs(std::env::var_os("SAKTI_CODEDB_BIN").map(|bin| ("SAKTI_CODEDB_BIN", bin)))
            .env("HOME", &self.root)
            .env("PATH", &self.root)
            .env("TOKIO_WORKER_THREADS", "2")
            .env("SAKTI_HOST_ADDR", "127.0.0.1:0")
            .env("SAKTI_HOST_DATA_DIR", &self.data)
            .env("SAKTI_VIBE_ACP_BIN", self.root.join("probe"))
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(File::create(&log).unwrap())
            .spawn()
            .unwrap();
        Host { child, log, calls }
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub struct Host {
    child: Child,
    log: PathBuf,
    calls: PathBuf,
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Host {
    fn diagnostics(&self) -> String {
        let mut file = File::open(&self.log).unwrap();
        let length = file.metadata().unwrap().len();
        file.seek(SeekFrom::Start(length.saturating_sub(8192)))
            .unwrap();
        let mut bytes = Vec::new();
        file.take(8192).read_to_end(&mut bytes).unwrap();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    pub async fn ready(&mut self) -> SocketAddr {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                let log = self.diagnostics();
                panic!("Host exited before readiness ({status}): {log}");
            }
            let log = self.diagnostics();
            if let Some(event) = log
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .find(|row| row["fields"]["event"] == "host_started")
            {
                let address = event["fields"]["address"].as_str().unwrap();
                let addr: SocketAddr = address.parse().unwrap();
                assert!(addr.ip().is_loopback() && addr.port() != 0, "{log}");
                return addr;
            }
            assert!(Instant::now() < deadline, "waiting for host_started: {log}");
            sleep(POLL).await;
        }
    }

    async fn exit(&mut self, probed: bool) -> ExitStatus {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                let mut calls = String::new();
                File::open(&self.calls)
                    .unwrap()
                    .take(512)
                    .read_to_string(&mut calls)
                    .unwrap();
                let probe: &[&str] = if probed {
                    &["initialize", "_auth/status", "session/new"]
                } else {
                    &[]
                };
                assert!(
                    calls.lines().eq(probe.iter().copied()),
                    "expected only an offline probe, got {calls:?}: {}",
                    self.diagnostics()
                );
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "waiting for Host exit: {}",
                self.diagnostics()
            );
            sleep(POLL).await;
        }
    }

    pub async fn stop(mut self) {
        let status = self.child.try_wait().unwrap();
        assert!(status.is_none(), "premature exit: {}", self.diagnostics());
        // SAFETY: this PID belongs to our still-unreaped child.
        let sent = unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) };
        assert_eq!(sent, 0);
        let status = self.exit(true).await;
        assert!(status.success(), "Host {status}: {}", self.diagnostics());
    }

    pub async fn expect_refusal(mut self, message: &str) {
        let status = self.exit(false).await;
        let log = self.diagnostics();
        assert_eq!(status.code(), Some(1), "{log}");
        assert!(log.contains(message), "{log}");
        assert!(!log.contains("host_started"), "{log}");
    }
}
