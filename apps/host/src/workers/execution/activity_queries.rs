// Written by `reylo generate:rust-sqlx` from src/workers/execution/activity_queries: edit the queries and run it again, never this file.

pub mod activity_installed {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/activity_installed.sql"),
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema\n              WHERE type = 'table' AND name = 'worker_activity_tools') AS installed\n"),
        "activity_installed.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT EXISTS(SELECT 1 FROM sqlite_schema\n              WHERE type = 'table' AND name = 'worker_activity_tools') AS installed\n";
    #[derive(Debug, Clone)]
    pub struct Params;
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub installed: bool,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<bool, _>(row, 0)?;
        Result::Ok(Row { installed: __reylo_0 })
    }
    impl Params {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Row>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            __reylo_decode(
                &reylo::__private::exactly_one(
                        reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL).fetch(db),
                        SQL,
                    )
                    .await?,
            )
        }
    }
}
pub mod finish_activity_tool {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/finish_activity_tool.sql"),
        "UPDATE worker_activity_tools SET status = :status\nWHERE operation_id = :operation_id AND ordinal = :ordinal AND status = 'running'\n  AND EXISTS (\n      SELECT 1 FROM worker_runs r JOIN worker_activity_runs a USING(operation_id)\n      WHERE r.operation_id = :operation_id AND r.reaped = 0\n        AND r.dispatch = 'dispatched' AND a.ended_ms IS NULL\n  )\n"),
        "finish_activity_tool.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE worker_activity_tools SET status = ?\nWHERE operation_id = ? AND ordinal = ? AND status = 'running'\n  AND EXISTS (\n      SELECT 1 FROM worker_runs r JOIN worker_activity_runs a USING(operation_id)\n      WHERE r.operation_id = ? AND r.reaped = 0\n        AND r.dispatch = 'dispatched' AND a.ended_ms IS NULL\n  )\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub status: &'a str,
        pub operation_id: &'a str,
        pub ordinal: i64,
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
                    .bind(Clone::clone(&self.status))
                    .bind(Clone::clone(&self.operation_id))
                    .bind(Clone::clone(&self.ordinal))
                    .bind(Clone::clone(&self.operation_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod start_activity_run {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/start_activity_run.sql"),
        "INSERT OR IGNORE INTO worker_activity_runs(operation_id, started_ms)\nSELECT operation_id, :started_ms::integer FROM worker_runs\nWHERE operation_id = :operation_id AND dispatch = 'dispatched' AND reaped = 0\n"),
        "start_activity_run.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT OR IGNORE INTO worker_activity_runs(operation_id, started_ms)\nSELECT operation_id, CAST(? AS INTEGER) FROM worker_runs\nWHERE operation_id = ? AND dispatch = 'dispatched' AND reaped = 0\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub started_ms: i64,
        pub operation_id: &'a str,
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
                    .bind(Clone::clone(&self.started_ms))
                    .bind(Clone::clone(&self.operation_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod start_activity_tool {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/start_activity_tool.sql"),
        "INSERT OR IGNORE INTO worker_activity_tools(operation_id, ordinal, kind, path, status)\nSELECT a.operation_id, :ordinal::integer, :kind::text, :path::nullable(text), 'running'\nFROM worker_activity_runs a JOIN worker_runs r USING(operation_id)\nWHERE r.operation_id = :operation_id AND r.dispatch = 'dispatched' AND r.reaped = 0\n  AND a.ended_ms IS NULL\n"),
        "start_activity_tool.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT OR IGNORE INTO worker_activity_tools(operation_id, ordinal, kind, path, status)\nSELECT a.operation_id, CAST(? AS INTEGER), CAST(? AS TEXT), CAST(? AS TEXT), 'running'\nFROM worker_activity_runs a JOIN worker_runs r USING(operation_id)\nWHERE r.operation_id = ? AND r.dispatch = 'dispatched' AND r.reaped = 0\n  AND a.ended_ms IS NULL\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub ordinal: i64,
        pub kind: &'a str,
        pub path: Option<&'a str>,
        pub operation_id: &'a str,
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
                    .bind(Clone::clone(&self.ordinal))
                    .bind(Clone::clone(&self.kind))
                    .bind(
                        match &self.path {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.operation_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
