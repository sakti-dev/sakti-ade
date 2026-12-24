// Written by `reylo generate:rust-sqlx` from src/db/dispatch_retry_queries: edit the queries and run it again, never this file.

pub mod cancel {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("dispatch_retry_queries/cancel.sql"),
        "-- Stop and supersession settle the whole logical operation, whatever attempt it\n-- reached, so a Stop racing a claim always wins.\nUPDATE dispatch_retries\nSET state = 'settled',\n    outcome = 'cancelled',\n    claim_owner = NULL,\n    claim_expires_ms = NULL,\n    updated_ms = :now_ms\nWHERE scope = :scope\n  AND logical_id = :logical_id\n  AND state IN ('scheduled','claimed','parked')\n"),
        "cancel.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "-- Stop and supersession settle the whole logical operation, whatever attempt it\n-- reached, so a Stop racing a claim always wins.\nUPDATE dispatch_retries\nSET state = 'settled',\n    outcome = 'cancelled',\n    claim_owner = NULL,\n    claim_expires_ms = NULL,\n    updated_ms = ?\nWHERE scope = ?\n  AND logical_id = ?\n  AND state IN ('scheduled','claimed','parked')\n";
    /** Stop and supersession settle the whole logical operation, whatever attempt it
 reached, so a Stop racing a claim always wins.*/
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub now_ms: i64,
        pub scope: &'a str,
        pub logical_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<u64>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            Result::Ok(
                reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                    .bind(Clone::clone(&self.now_ms))
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.logical_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod claim {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("dispatch_retry_queries/claim.sql"),
        "-- Claim the earliest due wait whose conversation has nothing earlier live.\n-- A parked wait is paused behind its own exact resume, not live work, so it\n-- cannot deadlock a newly admitted turn. Other conversations always proceed.\nUPDATE dispatch_retries\nSET state = 'claimed',\n    claim_owner = :owner,\n    claim_expires_ms = CAST(:now_ms AS INTEGER) + CAST(:lease_ms AS INTEGER),\n    updated_ms = :now_ms\nWHERE seq = (\n    SELECT candidate.seq\n    FROM dispatch_retries candidate\n    WHERE candidate.state = 'scheduled'\n      AND candidate.not_before_ms <= :now_ms\n      AND NOT EXISTS (\n          SELECT 1\n          FROM dispatch_retries earlier\n          WHERE earlier.scope = candidate.scope\n            AND earlier.conversation = candidate.conversation\n            AND earlier.seq < candidate.seq\n            AND earlier.state IN ('scheduled','claimed')\n      )\n    ORDER BY candidate.seq\n    LIMIT 1\n)\nRETURNING retry_id, scope, conversation, logical_id, attempt_id, attempt_number,\n          failure_code, claim_expires_ms\n"),
        "claim.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "-- Claim the earliest due wait whose conversation has nothing earlier live.\n-- A parked wait is paused behind its own exact resume, not live work, so it\n-- cannot deadlock a newly admitted turn. Other conversations always proceed.\nUPDATE dispatch_retries\nSET state = 'claimed',\n    claim_owner = ?,\n    claim_expires_ms = CAST(? AS INTEGER) + CAST(? AS INTEGER),\n    updated_ms = ?\nWHERE seq = (\n    SELECT candidate.seq\n    FROM dispatch_retries candidate\n    WHERE candidate.state = 'scheduled'\n      AND candidate.not_before_ms <= ?\n      AND NOT EXISTS (\n          SELECT 1\n          FROM dispatch_retries earlier\n          WHERE earlier.scope = candidate.scope\n            AND earlier.conversation = candidate.conversation\n            AND earlier.seq < candidate.seq\n            AND earlier.state IN ('scheduled','claimed')\n      )\n    ORDER BY candidate.seq\n    LIMIT 1\n)\nRETURNING retry_id, scope, conversation, logical_id, attempt_id, attempt_number,\n          failure_code, claim_expires_ms\n";
    /** Claim the earliest due wait whose conversation has nothing earlier live.
 A parked wait is paused behind its own exact resume, not live work, so it
 cannot deadlock a newly admitted turn. Other conversations always proceed.*/
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub owner: Option<&'a str>,
        pub now_ms: i64,
        pub lease_ms: i64,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub retry_id: String,
        pub scope: String,
        pub conversation: String,
        pub logical_id: String,
        pub attempt_id: String,
        pub attempt_number: i64,
        pub failure_code: String,
        pub claim_expires_ms: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        let __reylo_3 = reylo::sqlx::Row::try_get::<String, _>(row, 3)?;
        let __reylo_4 = reylo::sqlx::Row::try_get::<String, _>(row, 4)?;
        let __reylo_5 = reylo::sqlx::Row::try_get::<i64, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<String, _>(row, 6)?;
        let __reylo_7 = reylo::sqlx::Row::try_get::<i64, _>(row, 7)?;
        Result::Ok(Row {
            retry_id: __reylo_0,
            scope: __reylo_1,
            conversation: __reylo_2,
            logical_id: __reylo_3,
            attempt_id: __reylo_4,
            attempt_number: __reylo_5,
            failure_code: __reylo_6,
            claim_expires_ms: __reylo_7,
        })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(
                            match &self.owner {
                                Option::Some(v) => Option::Some(Clone::clone(v)),
                                Option::None => Option::None,
                            },
                        )
                        .bind(Clone::clone(&self.now_ms))
                        .bind(Clone::clone(&self.lease_ms))
                        .bind(Clone::clone(&self.now_ms))
                        .bind(Clone::clone(&self.now_ms))
                        .fetch(db),
                    SQL,
                )
                .await?
            {
                Option::Some(row) => Result::Ok(Option::Some(__reylo_decode(&row)?)),
                Option::None => Result::Ok(Option::None),
            }
        }
    }
}
pub mod claim_exact {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("dispatch_retry_queries/claim_exact.sql"),
        "-- The local waiter that scheduled this exact successor claims it, never another\n-- operation's work, and never ahead of an earlier live wait in its own\n-- conversation. A parked wait is not live and blocks nothing.\nUPDATE dispatch_retries\nSET state = 'claimed',\n    claim_owner = :owner,\n    claim_expires_ms = CAST(:now_ms AS INTEGER) + CAST(:lease_ms AS INTEGER),\n    updated_ms = :now_ms\nWHERE retry_id = :retry_id\n  AND attempt_id = :attempt_id\n  AND state = 'scheduled'\n  AND not_before_ms <= :now_ms\n  AND NOT EXISTS (\n      SELECT 1\n      FROM dispatch_retries earlier\n      WHERE earlier.scope = dispatch_retries.scope\n        AND earlier.conversation = dispatch_retries.conversation\n        AND earlier.seq < dispatch_retries.seq\n        AND earlier.state IN ('scheduled','claimed')\n  )\nRETURNING retry_id, scope, conversation, logical_id, attempt_id, attempt_number,\n          failure_code, claim_expires_ms\n"),
        "claim_exact.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "-- The local waiter that scheduled this exact successor claims it, never another\n-- operation's work, and never ahead of an earlier live wait in its own\n-- conversation. A parked wait is not live and blocks nothing.\nUPDATE dispatch_retries\nSET state = 'claimed',\n    claim_owner = ?,\n    claim_expires_ms = CAST(? AS INTEGER) + CAST(? AS INTEGER),\n    updated_ms = ?\nWHERE retry_id = ?\n  AND attempt_id = ?\n  AND state = 'scheduled'\n  AND not_before_ms <= ?\n  AND NOT EXISTS (\n      SELECT 1\n      FROM dispatch_retries earlier\n      WHERE earlier.scope = dispatch_retries.scope\n        AND earlier.conversation = dispatch_retries.conversation\n        AND earlier.seq < dispatch_retries.seq\n        AND earlier.state IN ('scheduled','claimed')\n  )\nRETURNING retry_id, scope, conversation, logical_id, attempt_id, attempt_number,\n          failure_code, claim_expires_ms\n";
    /** The local waiter that scheduled this exact successor claims it, never another
 operation's work, and never ahead of an earlier live wait in its own
 conversation. A parked wait is not live and blocks nothing.*/
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub owner: Option<&'a str>,
        pub now_ms: i64,
        pub lease_ms: i64,
        pub retry_id: &'a str,
        pub attempt_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub retry_id: String,
        pub scope: String,
        pub conversation: String,
        pub logical_id: String,
        pub attempt_id: String,
        pub attempt_number: i64,
        pub failure_code: String,
        pub claim_expires_ms: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        let __reylo_3 = reylo::sqlx::Row::try_get::<String, _>(row, 3)?;
        let __reylo_4 = reylo::sqlx::Row::try_get::<String, _>(row, 4)?;
        let __reylo_5 = reylo::sqlx::Row::try_get::<i64, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<String, _>(row, 6)?;
        let __reylo_7 = reylo::sqlx::Row::try_get::<i64, _>(row, 7)?;
        Result::Ok(Row {
            retry_id: __reylo_0,
            scope: __reylo_1,
            conversation: __reylo_2,
            logical_id: __reylo_3,
            attempt_id: __reylo_4,
            attempt_number: __reylo_5,
            failure_code: __reylo_6,
            claim_expires_ms: __reylo_7,
        })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(
                            match &self.owner {
                                Option::Some(v) => Option::Some(Clone::clone(v)),
                                Option::None => Option::None,
                            },
                        )
                        .bind(Clone::clone(&self.now_ms))
                        .bind(Clone::clone(&self.lease_ms))
                        .bind(Clone::clone(&self.now_ms))
                        .bind(Clone::clone(&self.retry_id))
                        .bind(Clone::clone(&self.attempt_id))
                        .bind(Clone::clone(&self.now_ms))
                        .fetch(db),
                    SQL,
                )
                .await?
            {
                Option::Some(row) => Result::Ok(Option::Some(__reylo_decode(&row)?)),
                Option::None => Result::Ok(Option::None),
            }
        }
    }
}
pub mod exhaust {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("dispatch_retry_queries/exhaust.sql"),
        "-- The last physical attempt failed safely: no successor exists, so the wait is\n-- finished by the caller that observed that attempt and by nothing else.\nUPDATE dispatch_retries\nSET state = 'settled',\n    outcome = 'exhausted',\n    claim_owner = NULL,\n    claim_expires_ms = NULL,\n    updated_ms = :now_ms\nWHERE scope = :scope\n  AND logical_id = :logical_id\n  AND attempt_id = :attempt_id\n  AND state IN ('scheduled','claimed')\n"),
        "exhaust.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "-- The last physical attempt failed safely: no successor exists, so the wait is\n-- finished by the caller that observed that attempt and by nothing else.\nUPDATE dispatch_retries\nSET state = 'settled',\n    outcome = 'exhausted',\n    claim_owner = NULL,\n    claim_expires_ms = NULL,\n    updated_ms = ?\nWHERE scope = ?\n  AND logical_id = ?\n  AND attempt_id = ?\n  AND state IN ('scheduled','claimed')\n";
    /** The last physical attempt failed safely: no successor exists, so the wait is
 finished by the caller that observed that attempt and by nothing else.*/
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub now_ms: i64,
        pub scope: &'a str,
        pub logical_id: &'a str,
        pub attempt_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<u64>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            Result::Ok(
                reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                    .bind(Clone::clone(&self.now_ms))
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.logical_id))
                    .bind(Clone::clone(&self.attempt_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod park {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("dispatch_retry_queries/park.sql"),
        "-- Startup recovery: an unfinished wait keeps its row and its budget but grants no\n-- dispatch authority until the explicit Resume All re-admits it.\nUPDATE dispatch_retries\nSET state = 'parked',\n    claim_owner = NULL,\n    claim_expires_ms = NULL,\n    updated_ms = :now_ms\nWHERE state IN ('scheduled','claimed')\n"),
        "park.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "-- Startup recovery: an unfinished wait keeps its row and its budget but grants no\n-- dispatch authority until the explicit Resume All re-admits it.\nUPDATE dispatch_retries\nSET state = 'parked',\n    claim_owner = NULL,\n    claim_expires_ms = NULL,\n    updated_ms = ?\nWHERE state IN ('scheduled','claimed')\n";
    /** Startup recovery: an unfinished wait keeps its row and its budget but grants no
 dispatch authority until the explicit Resume All re-admits it.*/
    #[derive(Debug, Clone)]
    pub struct Params {
        pub now_ms: i64,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    impl Params {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<u64>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            Result::Ok(
                reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                    .bind(Clone::clone(&self.now_ms))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod read {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("dispatch_retry_queries/read.sql"),
        "SELECT retry_id, scope, conversation, logical_id, attempt_id, attempt_number,\n       not_before_ms, state, outcome, claim_owner, claim_expires_ms, failure_code, updated_ms\nFROM dispatch_retries\nWHERE scope = :scope AND logical_id = :logical_id\n"),
        "read.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT retry_id, scope, conversation, logical_id, attempt_id, attempt_number,\n       not_before_ms, state, outcome, claim_owner, claim_expires_ms, failure_code, updated_ms\nFROM dispatch_retries\nWHERE scope = ? AND logical_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub logical_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub retry_id: String,
        pub scope: String,
        pub conversation: String,
        pub logical_id: String,
        pub attempt_id: String,
        pub attempt_number: i64,
        pub not_before_ms: i64,
        pub state: String,
        pub outcome: Option<String>,
        pub claim_owner: Option<String>,
        pub claim_expires_ms: Option<i64>,
        pub failure_code: String,
        pub updated_ms: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        let __reylo_3 = reylo::sqlx::Row::try_get::<String, _>(row, 3)?;
        let __reylo_4 = reylo::sqlx::Row::try_get::<String, _>(row, 4)?;
        let __reylo_5 = reylo::sqlx::Row::try_get::<i64, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<i64, _>(row, 6)?;
        let __reylo_7 = reylo::sqlx::Row::try_get::<String, _>(row, 7)?;
        let __reylo_8 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 8)?;
        let __reylo_9 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 9)?;
        let __reylo_10 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 10)?;
        let __reylo_11 = reylo::sqlx::Row::try_get::<String, _>(row, 11)?;
        let __reylo_12 = reylo::sqlx::Row::try_get::<i64, _>(row, 12)?;
        Result::Ok(Row {
            retry_id: __reylo_0,
            scope: __reylo_1,
            conversation: __reylo_2,
            logical_id: __reylo_3,
            attempt_id: __reylo_4,
            attempt_number: __reylo_5,
            not_before_ms: __reylo_6,
            state: __reylo_7,
            outcome: __reylo_8,
            claim_owner: __reylo_9,
            claim_expires_ms: __reylo_10,
            failure_code: __reylo_11,
            updated_ms: __reylo_12,
        })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.scope))
                        .bind(Clone::clone(&self.logical_id))
                        .fetch(db),
                    SQL,
                )
                .await?
            {
                Option::Some(row) => Result::Ok(Option::Some(__reylo_decode(&row)?)),
                Option::None => Result::Ok(Option::None),
            }
        }
    }
}
pub mod reschedule {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("dispatch_retry_queries/reschedule.sql"),
        "-- One row per logical operation, advanced in place. The WHERE clause keeps a\n-- stale callback, a settled operation or a parked wait from minting a successor.\nINSERT INTO dispatch_retries (\n    retry_id, scope, conversation, logical_id, attempt_id, attempt_number,\n    not_before_ms, state, failure_code, updated_ms\n) VALUES (\n    :retry_id, :scope, :conversation, :logical_id, CAST(:successor AS TEXT), 2,\n    CAST(:failed_ms AS INTEGER) + CAST(:step_ms AS INTEGER), 'scheduled', :failure_code, :failed_ms\n)\nON CONFLICT(scope, logical_id) DO UPDATE SET\n    conversation = excluded.conversation,\n    attempt_id = excluded.attempt_id,\n    attempt_number = dispatch_retries.attempt_number + 1,\n    not_before_ms = excluded.updated_ms\n        + dispatch_retries.attempt_number * CAST(:step_ms AS INTEGER),\n    state = 'scheduled',\n    outcome = NULL,\n    claim_owner = NULL,\n    claim_expires_ms = NULL,\n    failure_code = excluded.failure_code,\n    updated_ms = excluded.updated_ms\nWHERE dispatch_retries.attempt_id = CAST(:attempt_id AS TEXT)\n  AND dispatch_retries.state IN ('scheduled','claimed')\n  AND dispatch_retries.attempt_number < CAST(:max_attempts AS INTEGER)\nRETURNING retry_id, attempt_number, not_before_ms\n"),
        "reschedule.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "-- One row per logical operation, advanced in place. The WHERE clause keeps a\n-- stale callback, a settled operation or a parked wait from minting a successor.\nINSERT INTO dispatch_retries (\n    retry_id, scope, conversation, logical_id, attempt_id, attempt_number,\n    not_before_ms, state, failure_code, updated_ms\n) VALUES (\n    ?, ?, ?, ?, CAST(? AS TEXT), 2,\n    CAST(? AS INTEGER) + CAST(? AS INTEGER), 'scheduled', ?, ?\n)\nON CONFLICT(scope, logical_id) DO UPDATE SET\n    conversation = excluded.conversation,\n    attempt_id = excluded.attempt_id,\n    attempt_number = dispatch_retries.attempt_number + 1,\n    not_before_ms = excluded.updated_ms\n        + dispatch_retries.attempt_number * CAST(? AS INTEGER),\n    state = 'scheduled',\n    outcome = NULL,\n    claim_owner = NULL,\n    claim_expires_ms = NULL,\n    failure_code = excluded.failure_code,\n    updated_ms = excluded.updated_ms\nWHERE dispatch_retries.attempt_id = CAST(? AS TEXT)\n  AND dispatch_retries.state IN ('scheduled','claimed')\n  AND dispatch_retries.attempt_number < CAST(? AS INTEGER)\nRETURNING retry_id, attempt_number, not_before_ms\n";
    /** One row per logical operation, advanced in place. The WHERE clause keeps a
 stale callback, a settled operation or a parked wait from minting a successor.*/
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub retry_id: &'a str,
        pub scope: &'a str,
        pub conversation: &'a str,
        pub logical_id: &'a str,
        pub successor: &'a str,
        pub failed_ms: i64,
        pub step_ms: i64,
        pub failure_code: &'a str,
        pub attempt_id: &'a str,
        pub max_attempts: i64,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub retry_id: String,
        pub attempt_number: i64,
        pub not_before_ms: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<i64, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<i64, _>(row, 2)?;
        Result::Ok(Row {
            retry_id: __reylo_0,
            attempt_number: __reylo_1,
            not_before_ms: __reylo_2,
        })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.retry_id))
                        .bind(Clone::clone(&self.scope))
                        .bind(Clone::clone(&self.conversation))
                        .bind(Clone::clone(&self.logical_id))
                        .bind(Clone::clone(&self.successor))
                        .bind(Clone::clone(&self.failed_ms))
                        .bind(Clone::clone(&self.step_ms))
                        .bind(Clone::clone(&self.failure_code))
                        .bind(Clone::clone(&self.failed_ms))
                        .bind(Clone::clone(&self.step_ms))
                        .bind(Clone::clone(&self.attempt_id))
                        .bind(Clone::clone(&self.max_attempts))
                        .fetch(db),
                    SQL,
                )
                .await?
            {
                Option::Some(row) => Result::Ok(Option::Some(__reylo_decode(&row)?)),
                Option::None => Result::Ok(Option::None),
            }
        }
    }
}
pub mod resume {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("dispatch_retry_queries/resume.sql"),
        "-- The explicit resume for exactly this logical operation at exactly this\n-- attempt, only after the role proved its own authorization. No pattern of\n-- un-parking every row exists here.\nUPDATE dispatch_retries\nSET state = 'scheduled',\n    updated_ms = :now_ms\nWHERE scope = :scope\n  AND logical_id = :logical_id\n  AND attempt_id = :attempt_id\n  AND state = 'parked'\n"),
        "resume.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "-- The explicit resume for exactly this logical operation at exactly this\n-- attempt, only after the role proved its own authorization. No pattern of\n-- un-parking every row exists here.\nUPDATE dispatch_retries\nSET state = 'scheduled',\n    updated_ms = ?\nWHERE scope = ?\n  AND logical_id = ?\n  AND attempt_id = ?\n  AND state = 'parked'\n";
    /** The explicit resume for exactly this logical operation at exactly this
 attempt, only after the role proved its own authorization. No pattern of
 un-parking every row exists here.*/
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub now_ms: i64,
        pub scope: &'a str,
        pub logical_id: &'a str,
        pub attempt_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<u64>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            Result::Ok(
                reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                    .bind(Clone::clone(&self.now_ms))
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.logical_id))
                    .bind(Clone::clone(&self.attempt_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod settle {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("dispatch_retry_queries/settle.sql"),
        "-- Settlement is conditioned on the claim owner and its authoritative attempt, so\n-- a stale callback, a cancelled wait or a later attempt cannot be settled.\nUPDATE dispatch_retries\nSET state = 'settled',\n    outcome = :outcome,\n    claim_owner = NULL,\n    claim_expires_ms = NULL,\n    updated_ms = :now_ms\nWHERE retry_id = :retry_id\n  AND attempt_id = :attempt_id\n  AND claim_owner = :claim_owner\n  AND state = 'claimed'\n"),
        "settle.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "-- Settlement is conditioned on the claim owner and its authoritative attempt, so\n-- a stale callback, a cancelled wait or a later attempt cannot be settled.\nUPDATE dispatch_retries\nSET state = 'settled',\n    outcome = ?,\n    claim_owner = NULL,\n    claim_expires_ms = NULL,\n    updated_ms = ?\nWHERE retry_id = ?\n  AND attempt_id = ?\n  AND claim_owner = ?\n  AND state = 'claimed'\n";
    /** Settlement is conditioned on the claim owner and its authoritative attempt, so
 a stale callback, a cancelled wait or a later attempt cannot be settled.*/
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub outcome: Option<&'a str>,
        pub now_ms: i64,
        pub retry_id: &'a str,
        pub attempt_id: &'a str,
        pub claim_owner: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<u64>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            Result::Ok(
                reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                    .bind(
                        match &self.outcome {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.now_ms))
                    .bind(Clone::clone(&self.retry_id))
                    .bind(Clone::clone(&self.attempt_id))
                    .bind(Clone::clone(&self.claim_owner))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
