use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Result, params};
use sakti_protocol::{CodemodeWsEnvelope as Envelope, CodemodeWsEvent as Event, ConversationScope};
use serde::Serialize;

pub(super) fn head(db: &Connection, scope: ConversationScope, id: &str) -> Result<u64> {
    db.query_row(
        "SELECT coalesce((SELECT last_seq FROM chat_stream_events WHERE scope=?1 AND conversation=?2 ORDER BY seq DESC LIMIT 1),0)",
        params![scope.as_str(), id],
        |row| row.get(0),
    )
}

fn encode(event: &Envelope) -> Result<String> {
    serde_json::to_string(event)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
}

fn decode(json: &str) -> Result<Envelope> {
    serde_json::from_str(json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
    })
}

pub(super) fn record(db: &Connection, event: &Envelope) -> Result<()> {
    let scope = event.scope.as_str();
    if let Event::TextDelta { delta } = &event.event {
        let previous: Option<(u64, String)> = db
            .query_row(
                "SELECT seq,envelope FROM (
                SELECT seq,envelope,turn,last_seq FROM chat_stream_events
                WHERE scope=?1 AND conversation=?2 ORDER BY seq DESC LIMIT 1
             ) WHERE turn=?3 AND last_seq=?4",
                params![scope, event.id, event.turn_id, event.seq - 1],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((seq, json)) = previous {
            let mut previous = decode(&json)?;
            if let Event::TextDelta { delta: text } = &mut previous.event
                && text.len() + delta.len() <= 8192
            {
                text.push_str(delta);
                db.execute(
                    "UPDATE chat_stream_events SET last_seq=?4,envelope=?5
                     WHERE scope=?1 AND conversation=?2 AND seq=?3",
                    params![scope, event.id, seq, event.seq, encode(&previous)?],
                )?;
                return Ok(());
            }
        }
    }
    db.execute(
        "INSERT INTO chat_stream_events(scope,conversation,turn,seq,last_seq,envelope)
         VALUES(?1,?2,?3,?4,?4,?5)",
        params![scope, event.id, event.turn_id, event.seq, encode(event)?],
    )?;
    Ok(())
}

#[derive(Serialize)]
pub(super) struct Snapshot {
    pub(super) cursor: u64,
    pub(super) before: Option<u64>,
    pub(super) events: Vec<Envelope>,
}

pub(super) fn snapshot(
    path: &Path,
    scope: ConversationScope,
    id: &str,
    before: Option<u64>,
) -> Result<Snapshot> {
    const PAGE_TURNS: usize = 16;
    const PAGE_BYTES: usize = 1024 * 1024;
    let mut db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(std::time::Duration::from_secs(2))?;
    let tx = db.transaction()?;
    let cursor = head(&tx, scope, id)?;
    let mut turns = tx.prepare(
        "SELECT turn,min(seq) AS first FROM chat_stream_events WHERE scope=?1 AND conversation=?2
         GROUP BY turn HAVING first<?3 ORDER BY first DESC LIMIT ?4",
    )?;
    let candidates = turns
        .query_map(
            params![
                scope.as_str(),
                id,
                before.unwrap_or(cursor + 1),
                PAGE_TURNS + 1
            ],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?)),
        )?
        .collect::<Result<Vec<_>>>()?;
    let mut query = tx.prepare(
        "SELECT envelope FROM chat_stream_events
         WHERE scope=?1 AND conversation=?2 AND turn=?3 ORDER BY seq",
    )?;
    let mut events = Vec::new();
    let mut size = 0;
    let mut accepted = 0;
    for (turn, _) in candidates.iter().take(PAGE_TURNS) {
        let mut turn_events = Vec::new();
        let mut turn_size = 0;
        for json in query.query_map(params![scope.as_str(), id, turn], |row| {
            row.get::<_, String>(0)
        })? {
            let json = json?;
            turn_size += json.len();
            if turn_size + size > PAGE_BYTES {
                break;
            }
            turn_events.push(decode(&json)?);
        }
        if turn_size + size > PAGE_BYTES {
            if accepted == 0 {
                // This turn exceeds one page on its own. Its ordinary role
                // transcript is still available to the Client.
                accepted += 1;
            }
            break;
        }
        size += turn_size;
        accepted += 1;
        events.extend(turn_events);
    }
    events.sort_unstable_by_key(|event| event.seq);
    let before = if accepted < candidates.len() {
        accepted.checked_sub(1).map(|index| candidates[index].1)
    } else {
        None
    };
    Ok(Snapshot {
        cursor,
        before,
        events,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_whole_turns_and_keeps_the_stream_cursor_after_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("chat.sqlite3");
        let db = Connection::open(&path).unwrap();
        db.execute_batch(include_str!("../../sql/migrations/startup-chat-stream.sql"))
            .unwrap();
        let scope = ConversationScope::Plan;
        for seq in 1_u64..=34 {
            record(
                &db,
                &Envelope {
                    scope,
                    id: "captain".into(),
                    turn_id: format!("turn-{}", seq.div_ceil(2)),
                    seq,
                    ts_ms: 1000 + seq,
                    event: Event::TextDelta { delta: "x".into() },
                },
            )
            .unwrap();
        }
        drop(db);
        let latest = snapshot(&path, scope, "captain", None).unwrap();
        assert_eq!(latest.cursor, 34);
        assert_eq!(latest.before, Some(3));
        assert_eq!(latest.events.len(), 16);
        let older = snapshot(&path, scope, "captain", latest.before).unwrap();
        assert_eq!(older.cursor, latest.cursor);
        assert_eq!(older.before, None);
        assert_eq!(older.events.len(), 1);
        assert_eq!(
            older.events[0].event,
            Event::TextDelta { delta: "xx".into() }
        );
        assert!(
            snapshot(&path, ConversationScope::Specify, "captain", None)
                .unwrap()
                .events
                .is_empty()
        );
    }
}
