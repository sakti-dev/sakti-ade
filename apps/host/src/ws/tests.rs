use super::*;
use reylo::sqlx::{self, Connection as _, SqliteConnection, sqlite::SqliteConnectOptions};
use sakti_protocol::{ApprovalStatus, ToolActivity, ToolStatus};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::{Barrier, mpsc as std_mpsc},
    time::{Duration, Instant},
};
use tokio::sync::broadcast::error::{RecvError, TryRecvError};

use CodemodeWsEvent as Event;
use ConversationScope::{Plan, Specify};

pub(crate) fn delta(s: &str) -> Event {
    Event::TextDelta { delta: s.into() }
}

pub(crate) fn examples() -> Vec<Event> {
    let mut tool: ToolActivity = serde_json::from_value(json!({
        "ordinal": 1, "kind": "read", "name": "read", "status": "running"
    }))
    .unwrap();
    let started = Event::ToolStarted { tool: tool.clone() };
    tool.path = Some("README.md".into());
    let updated = Event::ToolUpdated { tool: tool.clone() };
    tool.status = ToolStatus::Completed;
    vec![
        delta("Hel"),
        delta("lo"),
        Event::ThinkingDelta {
            delta: "hmm".into(),
        },
        started,
        updated,
        Event::ToolFinished { tool },
        Event::ScriptUpdated {
            script: serde_json::from_value(json!({
                "script_id": "s", "line_count": 1, "status": "running", "code": "return 1"
            }))
            .unwrap(),
        },
        Event::SubagentUpdated {
            ordinal: None,
            run: serde_json::from_value(json!({
                "id": "r", "preset": "read", "title": "Review", "task": "Review", "reply": "",
                "status": "running", "started_ms": 12
            }))
            .unwrap(),
        },
        Event::ApprovalPending {
            ordinal: None,
            approval: serde_json::from_value(json!({
                "approval_id": "a", "scope": "plan", "conversation_id": "conv-1", "turn_id": "t",
                "script_id": "s", "tool_name": "read", "title": "Read?", "summary": "Review",
                "can_switch_mode": false, "status": "pending", "created_ms": 14
            }))
            .unwrap(),
        },
        Event::ApprovalResolved {
            approval_id: "a".into(),
            status: ApprovalStatus::Approved,
        },
        Event::TurnFinished {
            status: "completed".into(),
            error: None,
            error_detail: None,
        },
    ]
}

#[test]
fn all_event_kinds_are_immediately_observable() {
    let hub = WsHub::new();
    let mut sub = hub.subscribe(Plan, "conv-1".into(), None);
    for (i, event) in examples().into_iter().enumerate() {
        let seq = hub.publish(Plan, "conv-1", "t", event.clone());
        assert_eq!(seq, i as u64 + 1);
        let env = sub.live.rx.try_recv().unwrap();
        assert_eq!(
            (env.seq, env.event, env.turn_id.as_str()),
            (seq, event, "t")
        );
        assert_eq!(sub.live.rx.try_recv(), Err(TryRecvError::Empty));
    }
}

#[test]
fn concurrent_publishers_and_subscriber_have_one_contiguous_cut() {
    let hub = WsHub::new();
    let start = Barrier::new(4);
    let mut sub = std::thread::scope(|s| {
        for scope in [Plan, Plan, Specify] {
            let hub = &hub;
            let start = &start;
            s.spawn(move || {
                start.wait();
                for _ in 0..32 {
                    hub.publish(scope, "shared", "turn", delta("a"));
                }
            });
        }
        start.wait();
        hub.subscribe(Plan, "shared".into(), Some(0))
    });
    assert_eq!(hub.current_seq(Plan, "shared"), 64);
    assert_eq!(hub.current_seq(Specify, "shared"), 32);
    let ReplayOutcome::Events(mut all) = sub.replay else {
        panic!("unexpected gap")
    };
    while let Ok(env) = sub.live.rx.try_recv() {
        all.push(env);
    }
    assert!(all.iter().all(|e| e.scope == Plan && e.id == "shared"));
    assert!(all.iter().map(|e| e.seq).eq(1..=64));
}

#[test]
fn replay_floor_inclusive_head_future_and_restart() {
    let hub = WsHub::new();
    let head = REPLAY_CAPACITY as u64 + 2;
    for _ in 0..head {
        hub.publish(Plan, "c", "t", delta("x"));
    }
    let replay = |after| hub.subscribe(Plan, "c".into(), after).replay;
    let ReplayOutcome::Events(events) = replay(Some(2)) else {
        panic!("expected replay")
    };
    assert!(events.iter().map(|e| e.seq).eq(3..=head));
    for after in [Some(head), None] {
        assert!(matches!(replay(after), ReplayOutcome::Events(v) if v.is_empty()));
    }
    for after in [1, head + 1] {
        assert!(matches!(
            replay(Some(after)),
            ReplayOutcome::ResyncRequired { .. }
        ));
    }
    assert!(matches!(
        WsHub::new().subscribe(Plan, "c".into(), Some(head)).replay,
        ReplayOutcome::ResyncRequired { .. }
    ));
}

#[tokio::test]
async fn slow_receiver_reports_lag_then_retained_events() {
    let hub = WsHub::new();
    let mut sub = hub.subscribe(Plan, "c".into(), None);
    for _ in 0..=CHANNEL_CAPACITY {
        hub.publish(Plan, "c", "turn", delta("x"));
    }
    assert_eq!(sub.live.rx.recv().await, Err(RecvError::Lagged(1)));
    assert_eq!(sub.live.rx.try_recv().unwrap().seq, 2);
}

#[test]
fn eviction_preserves_watermarks_and_unknown_ids_leave_no_trace() {
    let hub = WsHub::new();
    drop(hub.subscribe(Plan, "unknown".into(), None));
    assert!(hub.0.lock().unwrap().streams.is_empty());
    let active = hub.subscribe(Plan, "active".into(), None);
    hub.publish(Plan, "active", "t", delta("held"));
    for n in 0..=IDLE_RING_LIMIT {
        hub.publish(Plan, n.to_string(), "t", delta("x"));
    }
    assert_eq!(hub.0.lock().unwrap().streams.len(), IDLE_RING_LIMIT + 1);
    assert_eq!(hub.current_seq(Plan, "0"), 1);
    assert!(matches!(
        hub.subscribe(Plan, "0".into(), Some(0)).replay,
        ReplayOutcome::ResyncRequired { .. }
    ));
    assert_eq!(hub.publish(Plan, "0", "t", delta("new")), 2);
    assert_eq!(hub.subscriber_count(Plan, "active"), 1);
    drop(active);
    assert_eq!(hub.subscriber_count(Plan, "active"), 0);
}

async fn history_hub(busy_timeout: Duration) -> (tempfile::TempDir, PathBuf, WsHub) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("host.sqlite3");
    let mut db = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true),
    )
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../../tests/fixtures/schema/chat-stream.sql"))
        .execute(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    let hub = WsHub::with_history_timeout(&path, busy_timeout).unwrap();
    (directory, path, hub)
}

fn wait_for(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !condition() {
        assert!(
            Instant::now() < deadline,
            "condition never became true before the deadline"
        );
        std::thread::yield_now();
    }
}

/// A second connection that owns SQLite's write lock for a bounded window.
struct LockHolder {
    release: Option<std_mpsc::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl LockHolder {
    fn write(path: &Path) -> Self {
        Self::start(path, "BEGIN IMMEDIATE")
    }

    fn exclusive(path: &Path) -> Self {
        Self::start(path, "BEGIN EXCLUSIVE")
    }

    fn start(path: &Path, statement: &'static str) -> Self {
        let (ready_tx, ready_rx) = std_mpsc::channel();
        let (release_tx, release_rx) = std_mpsc::channel();
        let path = path.to_owned();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let mut db = SqliteConnection::connect_with(
                    &SqliteConnectOptions::new()
                        .filename(&path)
                        .busy_timeout(Duration::from_secs(5)),
                )
                .await
                .unwrap();
                let tx = db.begin_with(statement).await.unwrap();
                ready_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                tx.commit().await.unwrap();
            });
        });
        ready_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("lock holder acquired SQLite's write lock");
        Self {
            release: Some(release_tx),
            thread: Some(thread),
        }
    }

    fn release(mut self) {
        if let Some(tx) = self.release.take() {
            let _ = tx.send(());
        }
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

impl Drop for LockHolder {
    fn drop(&mut self) {
        if let Some(tx) = self.release.take() {
            let _ = tx.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

// Transient contention: a brief writer recovers inside the busy window, and
// the event is observable only after SQLite commits it.
#[tokio::test]
async fn transient_journal_lock_waits_then_commits_before_broadcasting() {
    let (_directory, path, hub) = history_hub(Duration::from_secs(2)).await;
    let mut sub = hub.subscribe(Plan, "conv".into(), None);
    assert_eq!(sub.head, 0);
    let lock = LockHolder::write(&path);
    let publisher = {
        let hub = hub.clone();
        std::thread::spawn(move || hub.publish(Plan, "conv", "turn", delta("Hel")))
    };
    // The publisher holds the registry only once it is inside the journal.
    wait_for(|| hub.0.try_lock().is_err());
    // Durable-before-broadcast: no frame and no sequence before the commit.
    assert_eq!(sub.live.rx.try_recv(), Err(TryRecvError::Empty));
    lock.release();
    assert_eq!(publisher.join().unwrap(), 1);
    let first = sub.live.rx.try_recv().unwrap();
    assert_eq!((first.seq, first.event), (1, delta("Hel")));
    assert_eq!(hub.current_seq(Plan, "conv"), 1);
    let snapshot = history::snapshot(&path, Plan, "conv", None).await.unwrap();
    assert_eq!(snapshot.cursor, 1);
    assert_eq!(snapshot.events.len(), 1);
    assert_eq!(snapshot.events[0].event, delta("Hel"));
}

// Sustained contention: the write is abandoned with an observable failure and
// the stream neither advances nor broadcasts; the next write recovers.
#[tokio::test]
async fn exhausted_journal_write_reports_failure_and_never_reuses_sequence() {
    let (_directory, path, hub) = history_hub(Duration::from_millis(120)).await;
    let mut sub = hub.subscribe(Plan, "fresh".into(), None);
    assert_eq!(sub.head, 0);
    let lock = LockHolder::write(&path);
    assert_eq!(hub.publish(Plan, "fresh", "turn", delta("lost")), 0);
    assert_eq!(sub.live.rx.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(hub.current_seq(Plan, "fresh"), 0);
    lock.release();
    let snapshot = history::snapshot(&path, Plan, "fresh", None).await.unwrap();
    assert_eq!(snapshot.cursor, 0);
    assert!(snapshot.events.is_empty());
    assert_eq!(hub.publish(Plan, "fresh", "turn", delta("kept")), 1);
    let first = sub.live.rx.try_recv().unwrap();
    assert_eq!((first.seq, first.event), (1, delta("kept")));
    assert_eq!(hub.current_seq(Plan, "fresh"), 1);
}

// An unreadable durable head must fail closed. Treating it as an empty stream
// would restart the sequence and overwrite committed rows.
#[tokio::test]
async fn unreadable_head_fails_closed_then_resumes_the_durable_sequence() {
    let (_directory, path, hub) = history_hub(Duration::from_secs(2)).await;
    for seq in 1..=3_u64 {
        assert_eq!(
            hub.publish(Plan, "conv", format!("turn-{seq}"), delta("x")),
            seq
        );
    }
    let snapshot = history::snapshot(&path, Plan, "conv", None).await.unwrap();
    assert_eq!(snapshot.cursor, 3);
    // A restart forgets in-memory streams, so the next publish reads the head.
    let hub = WsHub::with_history_timeout(&path, Duration::from_millis(120)).unwrap();
    let lock = LockHolder::exclusive(&path);
    assert_eq!(hub.publish(Plan, "conv", "turn-4", delta("lost")), 0);
    assert_eq!(hub.current_seq(Plan, "conv"), 0);
    // Subscribing must not seed a stream from an unreadable head either.
    let rejected = hub.subscribe(Plan, "conv".into(), None);
    assert!(matches!(
        rejected.replay,
        ReplayOutcome::ResyncRequired { .. }
    ));
    assert_eq!(rejected.head, 0);
    drop(rejected);
    assert_eq!(hub.current_seq(Plan, "conv"), 0);
    lock.release();
    assert_eq!(hub.publish(Plan, "conv", "turn-4", delta("kept")), 4);
    let snapshot = history::snapshot(&path, Plan, "conv", None).await.unwrap();
    assert_eq!(snapshot.cursor, 4);
    assert!(snapshot.events.iter().any(|event| event.seq == 4));
}

// block_in_place keeps the runtime's only worker available while a publisher
// waits on the journal, so the competing writer can commit and release it.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn journal_wait_releases_the_only_worker_so_the_lock_holder_can_commit() {
    let (_directory, path, hub) = history_hub(Duration::from_secs(5)).await;
    let (acquired_tx, acquired_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let holder_path = path.clone();
    let holder = tokio::spawn(async move {
        let mut db =
            SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(&holder_path))
                .await
                .unwrap();
        let tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
        acquired_tx.send(()).unwrap();
        release_rx.await.unwrap();
        tx.commit().await.unwrap();
    });
    acquired_rx.await.unwrap();
    let publisher = {
        let hub = hub.clone();
        tokio::spawn(async move { hub.publish(Plan, "conv", "turn", delta("x")) })
    };
    // Once the publisher owns the registry the SQLite lock has it parked in the
    // journal write; the holder still needs a worker to commit.
    wait_for(|| hub.0.try_lock().is_err());
    release_tx.send(()).unwrap();
    let seq = tokio::time::timeout(Duration::from_secs(4), publisher)
        .await
        .expect("journal wait starved the only runtime worker")
        .unwrap();
    holder.await.unwrap();
    assert_eq!(seq, 1);
    assert_eq!(hub.current_seq(Plan, "conv"), 1);
}
