//! Only the Host binary may upgrade these databases. The fixture owns no Host modules.
use std::{
    env,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    net::SocketAddr,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::PathBuf,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use tokio::time::sleep;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(25);

pub struct Case(PathBuf);

impl Case {
    pub fn v13() -> Self {
        let root = env::temp_dir().join(format!("sakti-upgrade-{}", Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let case = Self(root.canonicalize().unwrap());
        fs::create_dir(case.0.join("data")).unwrap();
        let db = Connection::open(case.0.join("data/host.sqlite3")).unwrap();
        db.execute_batch(include_str!("v13.sql")).unwrap();
        db.execute_batch(include_str!("history.sql")).unwrap();

        // Only this offline probe and its interpreter are available to the Host.
        let python = env::split_paths(&env::var_os("PATH").unwrap())
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("python3"))
            .find(|path| path.is_file())
            .expect("python3 needed for the local ACP probe");
        symlink(python, case.0.join("python3")).unwrap();
        let peer = case.0.join("probe");
        fs::write(&peer, include_str!("peer.py")).unwrap();
        fs::set_permissions(peer, fs::Permissions::from_mode(0o700)).unwrap();
        case
    }

    pub fn db(&self) -> Connection {
        Connection::open_with_flags(
            self.0.join("data/host.sqlite3"),
            OpenFlags::SQLITE_OPEN_READ_WRITE,
        )
        .unwrap()
    }

    pub fn launch(&self) -> Host {
        let log = self.0.join("host.stderr");
        let calls = self.0.join("data/calls");
        File::create(&calls).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_sakti-host"))
            .env_clear()
            .envs(std::env::var_os("SAKTI_CODEDB_BIN").map(|bin| ("SAKTI_CODEDB_BIN", bin)))
            .env("HOME", &self.0)
            .env("PATH", &self.0)
            .env("TOKIO_WORKER_THREADS", "2")
            .env("SAKTI_HOST_ADDR", "127.0.0.1:0")
            .env("SAKTI_HOST_DATA_DIR", self.0.join("data"))
            .env("SAKTI_VIBE_ACP_BIN", self.0.join("probe"))
            .current_dir(&self.0)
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
        let _ = fs::remove_dir_all(&self.0);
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

    async fn exit(&mut self) -> ExitStatus {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                let mut calls = String::new();
                File::open(&self.calls)
                    .unwrap()
                    .take(512)
                    .read_to_string(&mut calls)
                    .unwrap();
                let probe = ["initialize", "_auth/status", "session/new"];
                assert!(
                    calls.lines().eq(probe),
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
        let status = self.exit().await;
        assert!(status.success(), "Host {status}: {}", self.diagnostics());
    }

    pub async fn expect_migration_failure(mut self) {
        let status = self.exit().await;
        let log = self.diagnostics();
        assert_eq!(status.code(), Some(1), "{log}");
        assert!(log.contains("Could not migrate Plan services"), "{log}");
        assert!(!log.contains("host_started"), "{log}");
    }
}
