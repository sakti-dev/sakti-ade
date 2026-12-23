//! Process-local instrumentation for a single ignored Host unit test. Standalone
//! adapter tests also mount worker_execution, but never arm these hooks.
use super::{PermissionMode, WorkerRun};
use reylo::sqlx::{self, SqliteConnection};
use sakti_runtime_contract::RunErrorCode;
use serde::Deserialize;
use std::{
    env, fs,
    os::unix::fs::MetadataExt,
    path::PathBuf,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Setup,
    First,
    Resume,
    Recovery,
    Cleanup,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Cut {
    Unknown,
    Written,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Case {
    nonce: String,
    phase: Phase,
    cut: Cut,
    pub agent: String,
    pub mode: PermissionMode,
    #[serde(default)]
    pub vibe_keyring: bool,
    #[serde(default)]
    pub codex_login: bool,
    pub attempt: String,
    marker: Option<String>,
}

pub(crate) static LIVE: OnceLock<Case> = OnceLock::new();

// The ignored unit test is run as a child, never by CARGO_BIN_EXE_sakti-host.
// Require a new owner-only tree, a private pipe challenge and the exact inode
// reserved by the parent. No argument can select an existing Host data root.
pub(crate) fn arm() {
    let case: Case = serde_json::from_reader(std::io::stdin().lock()).expect("live case");
    let nonce = uuid::Uuid::parse_str(&case.nonce).unwrap();
    assert_eq!(nonce.to_string(), case.nonce);
    assert_eq!(nonce.get_version_num(), 4);
    let attempt = uuid::Uuid::parse_str(&case.attempt).unwrap();
    assert_eq!(attempt.get_version_num(), 4);
    let parent = PathBuf::from(format!("/tmp/snr-{}", nonce.simple()));
    let root = parent.join("data");
    assert_eq!(
        env::var_os("SAKTI_HOST_DATA_DIR").as_deref(),
        Some(root.as_os_str())
    );
    assert_eq!(env::var("SAKTI_HOST_ADDR").unwrap(), "127.0.0.1:0");
    assert_eq!(root.canonicalize().unwrap(), root);
    let sentinel = parent.join("fixture");
    for path in [&parent, &root, &sentinel] {
        let m = path.symlink_metadata().unwrap();
        // SAFETY: geteuid takes no arguments.
        assert_eq!(m.uid(), unsafe { libc::geteuid() });
        if path == &sentinel {
            assert!(m.is_file() && m.nlink() == 1 && m.len() < 256);
            assert_eq!(m.mode() & 0o7777, 0o600);
        } else {
            assert!(m.is_dir());
            assert_eq!(m.mode() & 0o7777, 0o700);
        }
    }
    let m = root.metadata().unwrap();
    let stamp = format!("{}:{}:{}:{}", case.nonce, case.attempt, m.dev(), m.ino());
    assert!(fs::read_to_string(sentinel).unwrap() == stamp);
    assert_eq!(case.phase == Phase::First, case.marker.is_some());
    if let Some(token) = &case.marker {
        assert!(token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit()));
    }
    if case.phase == Phase::Setup {
        assert!(fs::read_dir(&root).unwrap().next().is_none());
    } else {
        let file = root.join("host.sqlite3");
        let attempt = case.attempt.clone();
        let repo = parent.join("repo").to_str().map(str::to_owned);
        let mode_name = super::store::mode_name(case.mode);
        let ok = super::block_on_thread(async move {
            let mut db = crate::db::connect_sqlite(&file, crate::db::Policy::Observation).await?;
            sqlx::query_scalar::<_, bool>(
                "SELECT (SELECT count(*) FROM projects)=1 AND
                 (SELECT count(*) FROM lifecycle_worker_attempts)=1 AND EXISTS(
                   SELECT 1 FROM lifecycle_worker_attempts JOIN projects USING(project_id)
                   WHERE attempt_id=? AND root_path=? AND permission_mode=?)",
            )
            .bind(&attempt)
            .bind(repo.as_deref())
            .bind(mode_name)
            .fetch_one(&mut db)
            .await
        })
        .unwrap();
        assert!(ok);
    }
    assert!(LIVE.set(case).is_ok());
}

// Never claim a second job in the first Host. HTTP can still commit the
// queued message. The reopened Host has no such hold.
pub(super) async fn held(db: &mut SqliteConnection) -> sqlx::Result<bool> {
    if LIVE.get().is_some_and(|case| case.phase == Phase::Cleanup) {
        return Ok(true);
    }
    if LIVE.get().is_some_and(|case| case.phase == Phase::First) {
        return sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM worker_runs)")
            .fetch_one(db)
            .await;
    }
    if LIVE.get().is_some_and(|case| case.phase == Phase::Recovery)
        && sqlx::query_scalar::<_, bool>(
            "SELECT count(*)>=4 FROM mission_resumes WHERE completed=1",
        )
        .fetch_one(db)
        .await?
    {
        tracing::info!(event = "conformance_recovery_poll");
    }
    Ok(false)
}

// The challenge is injected only after a native prompt grant. It is absent
// from the immutable spec, repository, follow-up, and every later Host.
pub(super) fn frame(run: &WorkerRun, text: String, history: bool) -> Result<String, RunErrorCode> {
    let Some(case) = LIVE.get() else {
        return Ok(text);
    };
    if history || run.attempt.attempt_id != case.attempt || text.contains("\"prior\":") {
        return Err(RunErrorCode::PolicyUnsupported);
    }
    match (&case.marker, &run.follow_up) {
        (Some(marker), None) => Ok(format!(
            "{text}\nThis is a no-op memory check. Do not use tools or edit anything. \
             Remember the one-time marker {marker} within this session. Reply exactly ACK."
        )),
        (None, Some(turn)) if turn.prior.is_empty() => {
            // The test challenge is the current user message, not the
            // repeated slice objective inside the normal Worker prompt.
            Ok(format!(
                "{text}\nFor this no-op test, follow the current message: {}",
                turn.text
            ))
        }
        _ => Err(RunErrorCode::PolicyUnsupported),
    }
}

fn kill_child() -> ! {
    // SAFETY: signal only this dedicated, opted-in test process.
    unsafe { libc::raise(libc::SIGKILL) };
    panic!("SIGKILL failed");
}

// The second write in this reopened Host is the third operation. Instrument
// only successful writes, before any response is consumed by the adapter.
pub(crate) fn sent() {
    static WRITES: AtomicUsize = AtomicUsize::new(0);
    if let Some(case) = LIVE.get() {
        tracing::info!(event = "conformance_prompt_written");
        if case.phase == Phase::Resume
            && case.cut == Cut::Written
            && WRITES.fetch_add(1, Ordering::Relaxed) == 1
        {
            tracing::info!(event = "conformance_written_cut");
            kill_child();
        }
    }
}

// A different process and a different root. The real launcher and native
// negotiation ran; the durable dispatch barrier has not issued its ack.
pub(super) fn crash_cut(run: &WorkerRun) {
    if let Some(case) = LIVE.get()
        && case.phase == Phase::Resume
        && case.cut == Cut::Unknown
        && case.attempt == run.attempt.attempt_id
        && run
            .follow_up
            .as_ref()
            .is_some_and(|f| f.message_sequence == 2)
    {
        tracing::info!(event = "conformance_unknown_cut");
        kill_child();
    }
}
