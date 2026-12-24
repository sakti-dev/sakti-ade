use std::{path::Path, sync::mpsc, time::Duration};

use futures_util::TryStreamExt;
use reylo::sqlx::{self, Connection as _, SqliteConnection, sqlite::SqliteConnectOptions};
use sakti_protocol::{CodemodeWsEnvelope as Envelope, CodemodeWsEvent as Event, ConversationScope};
use serde::Serialize;

#[rustfmt::skip]
#[allow(dead_code, reason = "Reylo generates additional query methods")]
#[allow(clippy::clone_on_copy, reason = "Reylo 0.13 clones borrowed query parameters")]
#[path = "queries.rs"]
mod queries;

// Live publishers use a synchronous callback. The writer owns an independent
// runtime so the callback can wait for durable storage even on a Tokio worker.
pub(super) struct Writer {
    requests: mpsc::Sender<Request>,
}

// Match the Host Delivery write policy instead of failing the journal append
// while another Host connection briefly holds SQLite's write lock.
const WRITER_BUSY_TIMEOUT: Duration = Duration::from_secs(3);

enum Request {
    Head(
        ConversationScope,
        String,
        mpsc::SyncSender<sqlx::Result<u64>>,
    ),
    Record(Box<Envelope>, mpsc::SyncSender<sqlx::Result<()>>),
}

fn writer_closed() -> sqlx::Error {
    sqlx::Error::Protocol("Chat stream writer closed".into())
}

impl Writer {
    pub(super) fn open(path: &Path) -> sqlx::Result<Self> {
        Self::open_with_timeout(path, WRITER_BUSY_TIMEOUT)
    }

    pub(super) fn open_with_timeout(path: &Path, busy_timeout: Duration) -> sqlx::Result<Self> {
        let (requests, receiver) = mpsc::channel();
        let (ready, startup) = mpsc::sync_channel(1);
        let path = path.to_owned();
        std::thread::Builder::new()
            .name("chat-stream-writer".into())
            .spawn(move || {
                let started = (|| {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()?;
                    let db = runtime.block_on(open_writer(&path, busy_timeout))?;
                    Ok::<_, sqlx::Error>((runtime, db))
                })();
                match started {
                    Ok((runtime, mut db)) => {
                        if ready.send(Ok(())).is_err() {
                            return;
                        }
                        for request in receiver {
                            match request {
                                Request::Head(scope, id, reply) => {
                                    let _ = reply.send(runtime.block_on(head(
                                        &mut db,
                                        scope.as_str(),
                                        &id,
                                    )));
                                }
                                Request::Record(event, reply) => {
                                    let _ = reply.send(runtime.block_on(record(&mut db, &event)));
                                }
                            }
                        }
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                    }
                }
            })?;
        startup.recv().map_err(|_| writer_closed())??;
        Ok(Self { requests })
    }

    pub(super) fn head(&self, scope: ConversationScope, id: &str) -> sqlx::Result<u64> {
        self.request(|reply| Request::Head(scope, id.to_owned(), reply))
    }

    pub(super) fn record(&self, event: &Envelope) -> sqlx::Result<()> {
        self.request(|reply| Request::Record(Box::new(event.clone()), reply))
    }

    fn request<T>(
        &self,
        build: impl FnOnce(mpsc::SyncSender<sqlx::Result<T>>) -> Request,
    ) -> sqlx::Result<T> {
        let (reply, result) = mpsc::sync_channel(1);
        self.requests
            .send(build(reply))
            .map_err(|_| writer_closed())?;
        result.recv().map_err(|_| writer_closed())?
    }
}

async fn open_writer(path: &Path, busy_timeout: Duration) -> sqlx::Result<SqliteConnection> {
    let mut db = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .busy_timeout(busy_timeout),
    )
    .await?;
    sqlx::query(
        "SELECT scope, conversation, turn, seq, last_seq, envelope FROM chat_stream_events LIMIT 0",
    )
    .execute(&mut db)
    .await?;
    Ok(db)
}

async fn head(db: &mut SqliteConnection, scope: &str, conversation: &str) -> sqlx::Result<u64> {
    let row = queries::read_head::Query {
        scope,
        conversation,
    }
    .run(db)
    .await?;
    u64::try_from(row.cursor).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

fn encode(event: &Envelope) -> sqlx::Result<String> {
    serde_json::to_string(event).map_err(|error| sqlx::Error::Encode(Box::new(error)))
}

async fn record(db: &mut SqliteConnection, event: &Envelope) -> sqlx::Result<()> {
    let scope = event.scope.as_str();
    let conversation = &event.id;
    let turn = &event.turn_id;
    let seq = i64::try_from(event.seq).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
    if let Event::TextDelta { delta } = &event.event
        && let Some(row) = (queries::latest_delta::Query {
            scope,
            conversation,
            turn,
            previous_seq: seq - 1,
        })
        .run(&mut *db)
        .await?
    {
        let mut previous: Envelope = serde_json::from_str(&row.envelope)
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
        if let Event::TextDelta { delta: text } = &mut previous.event
            && text.len() + delta.len() <= 8192
        {
            text.push_str(delta);
            queries::extend_delta::Query {
                scope,
                conversation,
                seq: row.seq,
                last_seq: seq,
                envelope: &encode(&previous)?,
            }
            .run(db)
            .await?;
            return Ok(());
        }
    }
    queries::insert_event::Query {
        scope,
        conversation,
        turn,
        seq,
        envelope: &encode(event)?,
    }
    .run(db)
    .await?;
    Ok(())
}

#[derive(Serialize)]
pub(super) struct Snapshot {
    pub(super) cursor: u64,
    pub(super) before: Option<u64>,
    pub(super) events: Vec<Envelope>,
}

pub(super) async fn snapshot(
    path: &Path,
    scope: ConversationScope,
    id: &str,
    before: Option<u64>,
) -> sqlx::Result<Snapshot> {
    const PAGE_TURNS: usize = 16;
    const PAGE_BYTES: usize = 1024 * 1024;
    let mut db = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .read_only(true)
            .busy_timeout(Duration::from_secs(2)),
    )
    .await?;
    let mut tx = db.begin().await?;
    let scope = scope.as_str();
    let cursor = head(&mut tx, scope, id).await?;
    let before = i64::try_from(before.unwrap_or(cursor + 1))
        .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
    let candidates = queries::list_turns::Query {
        scope,
        conversation: id,
        before,
        limit: (PAGE_TURNS + 1) as i64,
    }
    .run(&mut *tx)
    .await?;
    let mut events = Vec::new();
    let mut size = 0;
    let mut accepted = 0;
    for candidate in candidates.iter().take(PAGE_TURNS) {
        let query = queries::read_turn_events::Query {
            scope,
            conversation: id,
            turn: &candidate.turn,
        };
        let mut rows = query.stream(&mut *tx);
        let mut turn_events = Vec::new();
        let mut turn_size = 0;
        let mut truncated = false;
        while let Some(row) = rows.try_next().await? {
            let bytes = row.envelope.len() + 1;
            if bytes + turn_size + size > PAGE_BYTES {
                truncated = true;
                break;
            }
            turn_size += bytes;
            turn_events.push(
                serde_json::from_str::<Envelope>(&row.envelope)
                    .map_err(|error| sqlx::Error::Decode(Box::new(error)))?,
            );
        }
        if truncated && accepted != 0 {
            break;
        }
        size += turn_size;
        accepted += 1;
        // If the newest turn exceeds a page, keep its latest frames. They
        // include pending permissions and terminal decisions needed on reopen.
        events.extend(turn_events);
        if truncated {
            break;
        }
    }
    events.sort_unstable_by_key(|event| event.seq);
    let before = if accepted < candidates.len() {
        accepted
            .checked_sub(1)
            .map(|index| u64::try_from(candidates[index].first))
            .transpose()
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))?
    } else {
        None
    };
    tx.commit().await?;
    Ok(Snapshot {
        cursor,
        before,
        events,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn oversized_turn_snapshot_preserves_the_latest_approval() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("chat.sqlite3");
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
        let writer = Writer::open(&path).unwrap();
        let scope = ConversationScope::Plan;
        let record = |seq, event| {
            writer
                .record(&Envelope {
                    scope,
                    id: "conv-1".into(),
                    turn_id: "t".into(),
                    seq,
                    ts_ms: 1000 + seq,
                    event,
                })
                .unwrap();
        };
        for seq in 1..=24 {
            record(
                seq,
                Event::ThinkingDelta {
                    delta: "x".repeat(48 * 1024),
                },
            );
        }
        let approval = super::super::tests::examples()
            .into_iter()
            .find(|event| matches!(event, Event::ApprovalPending { .. }))
            .unwrap();
        record(25, approval.clone());

        let current = snapshot(&path, scope, "conv-1", None).await.unwrap();
        assert_eq!(current.cursor, 25);
        assert_eq!(
            current.events.last().map(|frame| &frame.event),
            Some(&approval)
        );
        assert!(current.events[0].seq > 1);
        assert!(serde_json::to_vec(&current.events).unwrap().len() < 1024 * 1024);

        let resolved = Event::ApprovalResolved {
            approval_id: "a".into(),
            status: sakti_protocol::ApprovalStatus::Denied,
        };
        record(26, resolved.clone());
        let reconnected = snapshot(&path, scope, "conv-1", None).await.unwrap();
        assert_eq!(reconnected.cursor, 26);
        assert_eq!(
            reconnected.events.last().map(|frame| &frame.event),
            Some(&resolved)
        );
        assert!(
            reconnected
                .events
                .iter()
                .any(|frame| frame.event == approval)
        );
    }

    #[tokio::test]
    async fn pages_whole_turns_and_keeps_the_stream_cursor_after_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("chat.sqlite3");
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
        let db = Writer::open(&path).unwrap();
        let scope = ConversationScope::Plan;
        for seq in 1_u64..=34 {
            db.record(&Envelope {
                scope,
                id: "captain".into(),
                turn_id: format!("turn-{}", seq.div_ceil(2)),
                seq,
                ts_ms: 1000 + seq,
                event: Event::TextDelta { delta: "x".into() },
            })
            .unwrap();
        }
        assert_eq!(db.head(scope, "captain").unwrap(), 34);
        drop(db);
        let reopened = Writer::open(&path).unwrap();
        assert_eq!(reopened.head(scope, "captain").unwrap(), 34);
        let latest = snapshot(&path, scope, "captain", None).await.unwrap();
        assert_eq!(latest.cursor, 34);
        assert_eq!(latest.before, Some(3));
        assert_eq!(latest.events.len(), 16);
        let older = snapshot(&path, scope, "captain", latest.before)
            .await
            .unwrap();
        assert_eq!(older.cursor, latest.cursor);
        assert_eq!(older.before, None);
        assert_eq!(older.events.len(), 1);
        assert_eq!(
            older.events[0].event,
            Event::TextDelta { delta: "xx".into() }
        );
        assert!(
            snapshot(&path, ConversationScope::Specify, "captain", None)
                .await
                .unwrap()
                .events
                .is_empty()
        );
    }
}
