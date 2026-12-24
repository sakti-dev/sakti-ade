// Written by `reylo generate:rust-sqlx` from src/ws/queries: edit the queries and run it again, never this file.

pub mod extend_delta {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/extend_delta.sql"),
        "UPDATE chat_stream_events SET last_seq = :last_seq, envelope = :envelope\nWHERE scope = :scope AND conversation = :conversation AND seq = :seq\n"),
        "extend_delta.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE chat_stream_events SET last_seq = ?, envelope = ?\nWHERE scope = ? AND conversation = ? AND seq = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub last_seq: i64,
        pub envelope: &'a str,
        pub scope: &'a str,
        pub conversation: &'a str,
        pub seq: i64,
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
                    .bind(Clone::clone(&self.last_seq))
                    .bind(Clone::clone(&self.envelope))
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.conversation))
                    .bind(Clone::clone(&self.seq))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod insert_event {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/insert_event.sql"),
        "INSERT INTO chat_stream_events(scope, conversation, turn, seq, last_seq, envelope)\nVALUES (:scope, :conversation, :turn, :seq, :seq, :envelope)\n"),
        "insert_event.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO chat_stream_events(scope, conversation, turn, seq, last_seq, envelope)\nVALUES (?, ?, ?, ?, ?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub conversation: &'a str,
        pub turn: &'a str,
        pub seq: i64,
        pub envelope: &'a str,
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
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.conversation))
                    .bind(Clone::clone(&self.turn))
                    .bind(Clone::clone(&self.seq))
                    .bind(Clone::clone(&self.seq))
                    .bind(Clone::clone(&self.envelope))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod latest_delta {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/latest_delta.sql"),
        "SELECT seq, envelope FROM (\n    SELECT seq, envelope, turn, last_seq\n    FROM chat_stream_events WHERE scope = :scope AND conversation = :conversation\n    ORDER BY seq DESC LIMIT 1\n)\nWHERE turn = :turn AND last_seq = :previous_seq\n"),
        "latest_delta.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT seq, envelope FROM (\n    SELECT seq, envelope, turn, last_seq\n    FROM chat_stream_events WHERE scope = ? AND conversation = ?\n    ORDER BY seq DESC LIMIT 1\n)\nWHERE turn = ? AND last_seq = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub conversation: &'a str,
        pub turn: &'a str,
        pub previous_seq: i64,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub seq: i64,
        pub envelope: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<i64, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        Result::Ok(Row {
            seq: __reylo_0,
            envelope: __reylo_1,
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
                        .bind(Clone::clone(&self.conversation))
                        .bind(Clone::clone(&self.turn))
                        .bind(Clone::clone(&self.previous_seq))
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
pub mod list_turns {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/list_turns.sql"),
        "SELECT turn, MIN(seq) AS first\nFROM chat_stream_events\nWHERE scope = :scope AND conversation = :conversation\nGROUP BY turn\nHAVING first < :before::integer\nORDER BY first DESC\nLIMIT :limit\n"),
        "list_turns.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT turn, MIN(seq) AS first\nFROM chat_stream_events\nWHERE scope = ? AND conversation = ?\nGROUP BY turn\nHAVING first < CAST(? AS INTEGER)\nORDER BY first DESC\nLIMIT ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub conversation: &'a str,
        pub before: i64,
        pub limit: i64,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub turn: String,
        pub first: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<i64, _>(row, 1)?;
        Result::Ok(Row {
            turn: __reylo_0,
            first: __reylo_1,
        })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Vec<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                .bind(Clone::clone(&self.scope))
                .bind(Clone::clone(&self.conversation))
                .bind(Clone::clone(&self.before))
                .bind(Clone::clone(&self.limit))
                .fetch_all(db)
                .await?
                .iter()
                .map(__reylo_decode)
                .collect()
        }
        /// Runs the statement and hands its rows on one at a time, as they arrive.
        #[allow(dead_code)]
        pub fn stream<'e, 'c: 'e, E>(
            &self,
            db: E,
        ) -> reylo::__private::BoxStream<'e, reylo::sqlx::Result<Row>>
        where
            'a: 'e,
            E: 'e + reylo::sqlx::Executor<'c, Database = reylo::sqlx::Sqlite>,
        {
            reylo::__private::rows(
                reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.conversation))
                    .bind(Clone::clone(&self.before))
                    .bind(Clone::clone(&self.limit))
                    .fetch(db),
                __reylo_decode,
            )
        }
    }
}
pub mod read_head {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/read_head.sql"),
        "SELECT COALESCE((\n    SELECT last_seq FROM chat_stream_events\n    WHERE scope = :scope AND conversation = :conversation\n    ORDER BY seq DESC LIMIT 1\n), 0) AS cursor\n"),
        "read_head.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT COALESCE((\n    SELECT last_seq FROM chat_stream_events\n    WHERE scope = ? AND conversation = ?\n    ORDER BY seq DESC LIMIT 1\n), 0) AS cursor\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub conversation: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub cursor: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<i64, _>(row, 0)?;
        Result::Ok(Row { cursor: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Row>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            __reylo_decode(
                &reylo::__private::exactly_one(
                        reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                            .bind(Clone::clone(&self.scope))
                            .bind(Clone::clone(&self.conversation))
                            .fetch(db),
                        SQL,
                    )
                    .await?,
            )
        }
    }
}
pub mod read_turn_events {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/read_turn_events.sql"),
        "SELECT envelope\nFROM chat_stream_events\nWHERE scope = :scope AND conversation = :conversation AND turn = :turn\nORDER BY seq DESC\n"),
        "read_turn_events.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT envelope\nFROM chat_stream_events\nWHERE scope = ? AND conversation = ? AND turn = ?\nORDER BY seq DESC\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub conversation: &'a str,
        pub turn: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub envelope: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { envelope: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Vec<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                .bind(Clone::clone(&self.scope))
                .bind(Clone::clone(&self.conversation))
                .bind(Clone::clone(&self.turn))
                .fetch_all(db)
                .await?
                .iter()
                .map(__reylo_decode)
                .collect()
        }
        /// Runs the statement and hands its rows on one at a time, as they arrive.
        #[allow(dead_code)]
        pub fn stream<'e, 'c: 'e, E>(
            &self,
            db: E,
        ) -> reylo::__private::BoxStream<'e, reylo::sqlx::Result<Row>>
        where
            'a: 'e,
            E: 'e + reylo::sqlx::Executor<'c, Database = reylo::sqlx::Sqlite>,
        {
            reylo::__private::rows(
                reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.conversation))
                    .bind(Clone::clone(&self.turn))
                    .fetch(db),
                __reylo_decode,
            )
        }
    }
}
