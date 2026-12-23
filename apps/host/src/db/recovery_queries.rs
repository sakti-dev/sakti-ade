// Written by `reylo generate:rust-sqlx` from src/db/recovery_queries: edit the queries and run it again, never this file.

pub mod delete_bash_receipt {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("recovery_queries/delete_bash_receipt.sql"),
        "DELETE FROM codemode_bash_output\nWHERE id = :id\n"),
        "delete_bash_receipt.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "DELETE FROM codemode_bash_output\nWHERE id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub id: &'a str,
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
                    .bind(Clone::clone(&self.id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod interrupt_bash_receipt {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("recovery_queries/interrupt_bash_receipt.sql"),
        "UPDATE codemode_bash_output\nSET state = 'interrupted', exit_code = NULL, truncated = 1,\n    total_bytes = :total_bytes, ended_ms = MAX(started_ms, :ended_ms)\nWHERE id = :id AND state = 'writing'\n"),
        "interrupt_bash_receipt.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE codemode_bash_output\nSET state = 'interrupted', exit_code = NULL, truncated = 1,\n    total_bytes = ?, ended_ms = MAX(started_ms, ?)\nWHERE id = ? AND state = 'writing'\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub total_bytes: i64,
        pub ended_ms: i64,
        pub id: &'a str,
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
                    .bind(Clone::clone(&self.total_bytes))
                    .bind(Clone::clone(&self.ended_ms))
                    .bind(Clone::clone(&self.id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod interrupt_pending_approvals {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("recovery_queries/interrupt_pending_approvals.sql"),
        "UPDATE codemode_pending_approvals\nSET status = 'interrupted', resolved_ms = MAX(created_ms, :resolved_ms)\nWHERE status = 'pending'\n"),
        "interrupt_pending_approvals.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE codemode_pending_approvals\nSET status = 'interrupted', resolved_ms = MAX(created_ms, ?)\nWHERE status = 'pending'\n";
    #[derive(Debug, Clone)]
    pub struct Params {
        pub resolved_ms: i64,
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
                    .bind(Clone::clone(&self.resolved_ms))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod interrupt_script_runs {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("recovery_queries/interrupt_script_runs.sql"),
        "UPDATE codemode_runs\nSET status = 'interrupted', ended_ms = MAX(started_ms, :ended_ms), paused_line = NULL\nWHERE status = 'running'\n"),
        "interrupt_script_runs.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE codemode_runs\nSET status = 'interrupted', ended_ms = MAX(started_ms, ?), paused_line = NULL\nWHERE status = 'running'\n";
    #[derive(Debug, Clone)]
    pub struct Params {
        pub ended_ms: i64,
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
                    .bind(Clone::clone(&self.ended_ms))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod interrupt_subagent_runs {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("recovery_queries/interrupt_subagent_runs.sql"),
        "UPDATE subagent_runs\nSET status = 'interrupted', ended_ms = MAX(started_ms, :ended_ms)\nWHERE status = 'running'\n"),
        "interrupt_subagent_runs.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE subagent_runs\nSET status = 'interrupted', ended_ms = MAX(started_ms, ?)\nWHERE status = 'running'\n";
    #[derive(Debug, Clone)]
    pub struct Params {
        pub ended_ms: i64,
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
                    .bind(Clone::clone(&self.ended_ms))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod list_bash_receipts {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("recovery_queries/list_bash_receipts.sql"),
        "SELECT id, state, file_identity\nFROM codemode_bash_output\nORDER BY id\n"),
        "list_bash_receipts.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT id, state, file_identity\nFROM codemode_bash_output\nORDER BY id\n";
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
        pub id: String,
        pub state: String,
        pub file_identity: Vec<u8>,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<Vec<u8>, _>(row, 2)?;
        Result::Ok(Row {
            id: __reylo_0,
            state: __reylo_1,
            file_identity: __reylo_2,
        })
    }
    impl Params {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Vec<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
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
            E: 'e + reylo::sqlx::Executor<'c, Database = reylo::sqlx::Sqlite>,
        {
            reylo::__private::rows(
                reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL).fetch(db),
                __reylo_decode,
            )
        }
    }
}
