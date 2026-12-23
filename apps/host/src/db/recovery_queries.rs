// Written by `reylo generate:rust-sqlx` from src/db/recovery_queries: edit the queries and run it again, never this file.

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
