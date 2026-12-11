use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use sakti_protocol::{PlanSnapshot, PlanTurn, PlanTurnErrorCode, PlanTurnStatus, SubmitPlanTurn};
use serde::de::DeserializeOwned;

const COLUMNS: &str = "request_id, status, user_text, assistant_text, error_code";
const CONTEXT_BYTES: usize = 64 * 1024;

#[derive(Clone)]
pub(super) struct Store(PathBuf);

pub(super) enum Acceptance {
    New(PlanTurn),
    Replay(PlanTurn),
    IdConflict,
    Busy,
}

impl Store {
    pub(super) fn initialize(path: PathBuf) -> rusqlite::Result<Self> {
        let connection = Connection::open(&path)?;
        connection.execute_batch(
            "BEGIN IMMEDIATE;
             CREATE TABLE IF NOT EXISTS plan_turns (
               sequence INTEGER PRIMARY KEY,
               request_id TEXT NOT NULL UNIQUE,
               status TEXT NOT NULL,
               user_text TEXT NOT NULL,
               assistant_text TEXT NOT NULL DEFAULT '',
               error_code TEXT,
               CHECK (
                 (status IN ('running', 'completed') AND error_code IS NULL)
                 OR (status = 'interrupted' AND error_code IS NOT NULL
                     AND error_code = 'host_interrupted')
                 OR (status = 'failed' AND error_code IS NOT NULL AND error_code IN (
                   'harness_unavailable', 'harness_auth_required', 'harness_failed',
                   'harness_timeout', 'reply_too_large'))
               )
             );
             CREATE UNIQUE INDEX IF NOT EXISTS only_one_running
               ON plan_turns(status) WHERE status = 'running';
             UPDATE plan_turns SET status = 'interrupted', error_code = 'host_interrupted'
               WHERE status = 'running';
             COMMIT;",
        )?;
        Ok(Self(path))
    }

    pub(super) async fn snapshot(&self) -> rusqlite::Result<PlanSnapshot> {
        self.run(|connection| {
            let mut query = connection.prepare(&format!(
                "SELECT {COLUMNS} FROM plan_turns ORDER BY sequence"
            ))?;
            let turns = query
                .query_map([], decode_turn)?
                .collect::<Result<_, _>>()?;
            Ok(PlanSnapshot { turns })
        })
        .await
    }

    pub(super) async fn accept(&self, submission: SubmitPlanTurn) -> rusqlite::Result<Acceptance> {
        self.run(move |connection| {
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let existing = tx
                .query_row(
                    &format!("SELECT {COLUMNS} FROM plan_turns WHERE request_id = ?1"),
                    [&submission.request_id],
                    decode_turn,
                )
                .optional()?;
            if let Some(turn) = existing {
                return Ok(if turn.user_text == submission.text {
                    Acceptance::Replay(turn)
                } else {
                    Acceptance::IdConflict
                });
            }
            let running = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM plan_turns WHERE status = 'running')",
                [],
                |row| row.get::<_, bool>(0),
            )?;
            if running {
                return Ok(Acceptance::Busy);
            }
            tx.execute(
                "INSERT INTO plan_turns (request_id, status, user_text) VALUES (?1, 'running', ?2)",
                params![submission.request_id, submission.text],
            )?;
            tx.commit()?;
            Ok(Acceptance::New(PlanTurn {
                request_id: submission.request_id,
                status: PlanTurnStatus::Running,
                user_text: submission.text,
                assistant_text: String::new(),
                error_code: None,
            }))
        })
        .await
    }

    pub(super) async fn append(&self, request_id: &str, chunk: &str) -> rusqlite::Result<()> {
        let (id, chunk) = (request_id.to_owned(), chunk.to_owned());
        self.run(move |connection| {
            updated(connection.execute(
                "UPDATE plan_turns SET assistant_text = assistant_text || ?2
                 WHERE request_id = ?1 AND status = 'running'",
                params![id, chunk],
            )?)
        })
        .await
    }

    pub(super) async fn finish(
        &self,
        request_id: String,
        error: Option<PlanTurnErrorCode>,
    ) -> rusqlite::Result<()> {
        use PlanTurnErrorCode::*;
        let (status, code) = match error {
            None => ("completed", None),
            Some(HostInterrupted) => ("interrupted", Some("host_interrupted")),
            Some(HarnessUnavailable) => ("failed", Some("harness_unavailable")),
            Some(HarnessAuthRequired) => ("failed", Some("harness_auth_required")),
            Some(HarnessFailed) => ("failed", Some("harness_failed")),
            Some(HarnessTimeout) => ("failed", Some("harness_timeout")),
            Some(ReplyTooLarge) => ("failed", Some("reply_too_large")),
        };
        self.run(move |connection| {
            updated(connection.execute(
                "UPDATE plan_turns SET status = ?2, error_code = ?3
                 WHERE request_id = ?1 AND status = 'running'",
                params![request_id, status, code],
            )?)
        })
        .await
    }

    pub(super) async fn context(&self) -> rusqlite::Result<Vec<(String, String)>> {
        self.run(|connection| {
            let mut query = connection.prepare(
                "SELECT user_text, assistant_text FROM plan_turns
                 WHERE status = 'completed' ORDER BY sequence DESC",
            )?;
            let mut rows = query.query([])?;
            let mut remaining = CONTEXT_BYTES;
            let mut pairs = Vec::new();
            while let Some(row) = rows.next()? {
                let user: String = row.get(0)?;
                let assistant: String = row.get(1)?;
                let bytes = user.len() + assistant.len();
                if bytes > remaining {
                    break;
                }
                remaining -= bytes;
                pairs.push((user, assistant));
            }
            pairs.reverse();
            Ok(pairs)
        })
        .await
    }

    async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> rusqlite::Result<T> {
        let path = self.0.clone();
        tokio::task::spawn_blocking(move || operation(&mut open_existing(&path)?))
            .await
            .map_err(|_| rusqlite::Error::ExecuteReturnedResults)?
    }
}

fn open_existing(path: &Path) -> rusqlite::Result<Connection> {
    Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
}

fn updated(rows: usize) -> rusqlite::Result<()> {
    if rows == 1 {
        Ok(())
    } else {
        Err(rusqlite::Error::QueryReturnedNoRows)
    }
}

fn decode_enum<T: DeserializeOwned>(column: usize, text: String) -> rusqlite::Result<T> {
    T::deserialize(serde::de::value::StringDeserializer::<
        serde::de::value::Error,
    >::new(text))
    .map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn decode_turn(row: &Row<'_>) -> rusqlite::Result<PlanTurn> {
    Ok(PlanTurn {
        request_id: row.get(0)?,
        status: decode_enum(1, row.get(1)?)?,
        user_text: row.get(2)?,
        assistant_text: row.get(3)?,
        error_code: row
            .get::<_, Option<String>>(4)?
            .map(|text| decode_enum(4, text))
            .transpose()?,
    })
}
