// Written by `reylo generate:rust-sqlx` from src/db/activity_queries: edit the queries and run it again, never this file.

pub mod get_activity_subagent {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/get_activity_subagent.sql"),
        "SELECT id, preset, title, task, reply, status, started_ms, ended_ms\nFROM subagent_runs\nWHERE parent_scope = :parent_scope AND parent_id = :parent_id AND parent_ordinal = :parent_ordinal\n"),
        "get_activity_subagent.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT id, preset, title, task, reply, status, started_ms, ended_ms\nFROM subagent_runs\nWHERE parent_scope = ? AND parent_id = ? AND parent_ordinal = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub parent_scope: &'a str,
        pub parent_id: &'a str,
        pub parent_ordinal: i64,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub id: String,
        pub preset: String,
        pub title: String,
        pub task: String,
        pub reply: String,
        pub status: String,
        pub started_ms: i64,
        pub ended_ms: Option<i64>,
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
        let __reylo_5 = reylo::sqlx::Row::try_get::<String, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<i64, _>(row, 6)?;
        let __reylo_7 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 7)?;
        Result::Ok(Row {
            id: __reylo_0,
            preset: __reylo_1,
            title: __reylo_2,
            task: __reylo_3,
            reply: __reylo_4,
            status: __reylo_5,
            started_ms: __reylo_6,
            ended_ms: __reylo_7,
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
                        .bind(Clone::clone(&self.parent_scope))
                        .bind(Clone::clone(&self.parent_id))
                        .bind(Clone::clone(&self.parent_ordinal))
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
pub mod get_bash_call {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/get_bash_call.sql"),
        "SELECT detail_preview, project, path FROM conversation_tool_calls\nWHERE scope = :scope AND turn_id = :turn_id AND ordinal = :ordinal AND parent_script_id = :script_id\n"),
        "get_bash_call.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT detail_preview, project, path FROM conversation_tool_calls\nWHERE scope = ? AND turn_id = ? AND ordinal = ? AND parent_script_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub turn_id: &'a str,
        pub ordinal: i64,
        pub script_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub detail_preview: Option<String>,
        pub project: Option<String>,
        pub path: Option<String>,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 2)?;
        Result::Ok(Row {
            detail_preview: __reylo_0,
            project: __reylo_1,
            path: __reylo_2,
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
                        .bind(Clone::clone(&self.turn_id))
                        .bind(Clone::clone(&self.ordinal))
                        .bind(Clone::clone(&self.script_id))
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
pub mod get_script_window {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/get_script_window.sql"),
        "SELECT MIN(started_ms) AS started_ms,\n       CASE WHEN COUNT(ended_ms) = COUNT(*) THEN MAX(ended_ms) END AS ended_ms\nFROM codemode_runs\nWHERE scope = :scope AND turn_id = :turn_id\n"),
        "get_script_window.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT MIN(started_ms) AS started_ms,\n       CASE WHEN COUNT(ended_ms) = COUNT(*) THEN MAX(ended_ms) END AS ended_ms\nFROM codemode_runs\nWHERE scope = ? AND turn_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub turn_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub started_ms: Option<i64>,
        pub ended_ms: Option<i64>,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 1)?;
        Result::Ok(Row {
            started_ms: __reylo_0,
            ended_ms: __reylo_1,
        })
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
                            .bind(Clone::clone(&self.turn_id))
                            .fetch(db),
                        SQL,
                    )
                    .await?,
            )
        }
    }
}
pub mod get_turn_approval {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/get_turn_approval.sql"),
        "SELECT approval_id, scope, conversation_id, turn_id, script_id, tool_name, title, summary,\n       project, command, cwd, path, diff_preview, paused_line, current_mode, can_switch_mode, status, created_ms\nFROM codemode_pending_approvals\nWHERE scope = :scope AND turn_id = :turn_id AND status = 'pending'\nORDER BY created_ms, approval_id\nLIMIT 1\n"),
        "get_turn_approval.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT approval_id, scope, conversation_id, turn_id, script_id, tool_name, title, summary,\n       project, command, cwd, path, diff_preview, paused_line, current_mode, can_switch_mode, status, created_ms\nFROM codemode_pending_approvals\nWHERE scope = ? AND turn_id = ? AND status = 'pending'\nORDER BY created_ms, approval_id\nLIMIT 1\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub turn_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub approval_id: String,
        pub scope: String,
        pub conversation_id: String,
        pub turn_id: String,
        pub script_id: String,
        pub tool_name: String,
        pub title: String,
        pub summary: String,
        pub project: Option<String>,
        pub command: Option<String>,
        pub cwd: Option<String>,
        pub path: Option<String>,
        pub diff_preview: Option<String>,
        pub paused_line: Option<i64>,
        pub current_mode: Option<String>,
        pub can_switch_mode: i64,
        pub status: String,
        pub created_ms: i64,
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
        let __reylo_5 = reylo::sqlx::Row::try_get::<String, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<String, _>(row, 6)?;
        let __reylo_7 = reylo::sqlx::Row::try_get::<String, _>(row, 7)?;
        let __reylo_8 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 8)?;
        let __reylo_9 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 9)?;
        let __reylo_10 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 10)?;
        let __reylo_11 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 11)?;
        let __reylo_12 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 12)?;
        let __reylo_13 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 13)?;
        let __reylo_14 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 14)?;
        let __reylo_15 = reylo::sqlx::Row::try_get::<i64, _>(row, 15)?;
        let __reylo_16 = reylo::sqlx::Row::try_get::<String, _>(row, 16)?;
        let __reylo_17 = reylo::sqlx::Row::try_get::<i64, _>(row, 17)?;
        Result::Ok(Row {
            approval_id: __reylo_0,
            scope: __reylo_1,
            conversation_id: __reylo_2,
            turn_id: __reylo_3,
            script_id: __reylo_4,
            tool_name: __reylo_5,
            title: __reylo_6,
            summary: __reylo_7,
            project: __reylo_8,
            command: __reylo_9,
            cwd: __reylo_10,
            path: __reylo_11,
            diff_preview: __reylo_12,
            paused_line: __reylo_13,
            current_mode: __reylo_14,
            can_switch_mode: __reylo_15,
            status: __reylo_16,
            created_ms: __reylo_17,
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
                        .bind(Clone::clone(&self.turn_id))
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
pub mod list_tool_activity {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/list_tool_activity.sql"),
        "SELECT ordinal, name, failed, started_ms, ended_ms, kind, path, parent_script_id,\n       project, target_summary, detail_preview, duration_ms, parallel_group, pending_approval\nFROM conversation_tool_calls\nWHERE scope = :scope AND turn_id = :turn_id\nORDER BY ordinal\nLIMIT :limit\n"),
        "list_tool_activity.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT ordinal, name, failed, started_ms, ended_ms, kind, path, parent_script_id,\n       project, target_summary, detail_preview, duration_ms, parallel_group, pending_approval\nFROM conversation_tool_calls\nWHERE scope = ? AND turn_id = ?\nORDER BY ordinal\nLIMIT ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub turn_id: &'a str,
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
        pub ordinal: i64,
        pub name: String,
        pub failed: Option<i64>,
        pub started_ms: i64,
        pub ended_ms: Option<i64>,
        pub kind: Option<String>,
        pub path: Option<String>,
        pub parent_script_id: Option<String>,
        pub project: Option<String>,
        pub target_summary: Option<String>,
        pub detail_preview: Option<String>,
        pub duration_ms: Option<i64>,
        pub parallel_group: Option<String>,
        pub pending_approval: Option<i64>,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<i64, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 2)?;
        let __reylo_3 = reylo::sqlx::Row::try_get::<i64, _>(row, 3)?;
        let __reylo_4 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 4)?;
        let __reylo_5 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 6)?;
        let __reylo_7 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 7)?;
        let __reylo_8 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 8)?;
        let __reylo_9 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 9)?;
        let __reylo_10 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 10)?;
        let __reylo_11 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 11)?;
        let __reylo_12 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 12)?;
        let __reylo_13 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 13)?;
        Result::Ok(Row {
            ordinal: __reylo_0,
            name: __reylo_1,
            failed: __reylo_2,
            started_ms: __reylo_3,
            ended_ms: __reylo_4,
            kind: __reylo_5,
            path: __reylo_6,
            parent_script_id: __reylo_7,
            project: __reylo_8,
            target_summary: __reylo_9,
            detail_preview: __reylo_10,
            duration_ms: __reylo_11,
            parallel_group: __reylo_12,
            pending_approval: __reylo_13,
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
                .bind(Clone::clone(&self.turn_id))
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
                    .bind(Clone::clone(&self.turn_id))
                    .bind(Clone::clone(&self.limit))
                    .fetch(db),
                __reylo_decode,
            )
        }
    }
}
pub mod list_turn_scripts {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/list_turn_scripts.sql"),
        "SELECT script_id, line_count, status, ended_ms - started_ms AS duration_ms,\n       code, console_output, return_preview, error_message, error_line, paused_line, overflow_artifact_id\nFROM codemode_runs\nWHERE scope = :scope AND turn_id = :turn_id\nORDER BY ordinal, script_id\n"),
        "list_turn_scripts.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT script_id, line_count, status, ended_ms - started_ms AS duration_ms,\n       code, console_output, return_preview, error_message, error_line, paused_line, overflow_artifact_id\nFROM codemode_runs\nWHERE scope = ? AND turn_id = ?\nORDER BY ordinal, script_id\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub turn_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub script_id: String,
        pub line_count: i64,
        pub status: String,
        pub duration_ms: Option<i64>,
        pub code: String,
        pub console_output: Option<String>,
        pub return_preview: Option<String>,
        pub error_message: Option<String>,
        pub error_line: Option<i64>,
        pub paused_line: Option<i64>,
        pub overflow_artifact_id: Option<String>,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<i64, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        let __reylo_3 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 3)?;
        let __reylo_4 = reylo::sqlx::Row::try_get::<String, _>(row, 4)?;
        let __reylo_5 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 6)?;
        let __reylo_7 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 7)?;
        let __reylo_8 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 8)?;
        let __reylo_9 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 9)?;
        let __reylo_10 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 10)?;
        Result::Ok(Row {
            script_id: __reylo_0,
            line_count: __reylo_1,
            status: __reylo_2,
            duration_ms: __reylo_3,
            code: __reylo_4,
            console_output: __reylo_5,
            return_preview: __reylo_6,
            error_message: __reylo_7,
            error_line: __reylo_8,
            paused_line: __reylo_9,
            overflow_artifact_id: __reylo_10,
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
                .bind(Clone::clone(&self.turn_id))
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
                    .bind(Clone::clone(&self.turn_id))
                    .fetch(db),
                __reylo_decode,
            )
        }
    }
}
pub mod set_bash_call_target {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/set_bash_call_target.sql"),
        "UPDATE conversation_tool_calls SET project = :project, path = :path\nWHERE scope = :scope AND turn_id = :turn_id AND ordinal = :ordinal AND parent_script_id = :script_id\n  AND name = 'bash' AND failed IS NULL AND ended_ms IS NULL\n"),
        "set_bash_call_target.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE conversation_tool_calls SET project = ?, path = ?\nWHERE scope = ? AND turn_id = ? AND ordinal = ? AND parent_script_id = ?\n  AND name = 'bash' AND failed IS NULL AND ended_ms IS NULL\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub project: Option<&'a str>,
        pub path: Option<&'a str>,
        pub scope: &'a str,
        pub turn_id: &'a str,
        pub ordinal: i64,
        pub script_id: &'a str,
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
                        match &self.project {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(
                        match &self.path {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.turn_id))
                    .bind(Clone::clone(&self.ordinal))
                    .bind(Clone::clone(&self.script_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod set_parallel_group {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/set_parallel_group.sql"),
        "UPDATE conversation_tool_calls SET parallel_group = :parallel_group\nWHERE scope = :scope AND turn_id = :turn_id AND ordinal = :ordinal AND parent_script_id = :script_id\n"),
        "set_parallel_group.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE conversation_tool_calls SET parallel_group = ?\nWHERE scope = ? AND turn_id = ? AND ordinal = ? AND parent_script_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub parallel_group: Option<&'a str>,
        pub scope: &'a str,
        pub turn_id: &'a str,
        pub ordinal: i64,
        pub script_id: &'a str,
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
                        match &self.parallel_group {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.turn_id))
                    .bind(Clone::clone(&self.ordinal))
                    .bind(Clone::clone(&self.script_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod settle_child {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/settle_child.sql"),
        "UPDATE conversation_tool_calls SET failed = :failed, duration_ms = :duration_ms::nullable(integer),\n    detail_preview = coalesce(:detail_preview::nullable(text), detail_preview), pending_approval = NULL\nWHERE scope = :scope AND turn_id = :turn_id AND ordinal = :ordinal\n  AND failed IS NULL AND ended_ms IS NULL\n"),
        "settle_child.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE conversation_tool_calls SET failed = ?, duration_ms = CAST(? AS INTEGER),\n    detail_preview = coalesce(CAST(? AS TEXT), detail_preview), pending_approval = NULL\nWHERE scope = ? AND turn_id = ? AND ordinal = ?\n  AND failed IS NULL AND ended_ms IS NULL\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub failed: Option<i64>,
        pub duration_ms: Option<i64>,
        pub detail_preview: Option<&'a str>,
        pub scope: &'a str,
        pub turn_id: &'a str,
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
                    .bind(
                        match &self.failed {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(
                        match &self.duration_ms {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(
                        match &self.detail_preview {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.turn_id))
                    .bind(Clone::clone(&self.ordinal))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod settle_tool {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/settle_tool.sql"),
        "UPDATE conversation_tool_calls SET failed = :failed\nWHERE scope = :scope AND turn_id = :turn_id AND ordinal = :ordinal\n  AND failed IS NULL AND ended_ms IS NULL\n"),
        "settle_tool.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE conversation_tool_calls SET failed = ?\nWHERE scope = ? AND turn_id = ? AND ordinal = ?\n  AND failed IS NULL AND ended_ms IS NULL\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub failed: Option<i64>,
        pub scope: &'a str,
        pub turn_id: &'a str,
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
                    .bind(
                        match &self.failed {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.turn_id))
                    .bind(Clone::clone(&self.ordinal))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod start_child {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("activity_queries/start_child.sql"),
        "INSERT INTO conversation_tool_calls (\n    scope, turn_id, ordinal, name, started_ms, kind, path,\n    parent_script_id, project, target_summary, detail_preview, parallel_group\n)\nSELECT :scope, :turn_id, next, :name, :started_ms, :kind, :path::nullable(text),\n    :parent_script_id::nullable(text), :project::nullable(text), :target_summary::nullable(text),\n    :detail_preview::nullable(text), :parallel_group::nullable(text)\nFROM (\n    SELECT coalesce(max(ordinal), 0) + 1 AS next\n    FROM conversation_tool_calls WHERE scope = :scope AND turn_id = :turn_id\n)\nWHERE next <= :limit::integer\nRETURNING ordinal\n"),
        "start_child.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO conversation_tool_calls (\n    scope, turn_id, ordinal, name, started_ms, kind, path,\n    parent_script_id, project, target_summary, detail_preview, parallel_group\n)\nSELECT ?, ?, next, ?, ?, ?, CAST(? AS TEXT),\n    CAST(? AS TEXT), CAST(? AS TEXT), CAST(? AS TEXT),\n    CAST(? AS TEXT), CAST(? AS TEXT)\nFROM (\n    SELECT coalesce(max(ordinal), 0) + 1 AS next\n    FROM conversation_tool_calls WHERE scope = ? AND turn_id = ?\n)\nWHERE next <= CAST(? AS INTEGER)\nRETURNING ordinal\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub turn_id: &'a str,
        pub name: &'a str,
        pub started_ms: i64,
        pub kind: Option<&'a str>,
        pub path: Option<&'a str>,
        pub parent_script_id: Option<&'a str>,
        pub project: Option<&'a str>,
        pub target_summary: Option<&'a str>,
        pub detail_preview: Option<&'a str>,
        pub parallel_group: Option<&'a str>,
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
        pub ordinal: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<i64, _>(row, 0)?;
        Result::Ok(Row { ordinal: __reylo_0 })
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
                        .bind(Clone::clone(&self.turn_id))
                        .bind(Clone::clone(&self.name))
                        .bind(Clone::clone(&self.started_ms))
                        .bind(
                            match &self.kind {
                                Option::Some(v) => Option::Some(Clone::clone(v)),
                                Option::None => Option::None,
                            },
                        )
                        .bind(
                            match &self.path {
                                Option::Some(v) => Option::Some(Clone::clone(v)),
                                Option::None => Option::None,
                            },
                        )
                        .bind(
                            match &self.parent_script_id {
                                Option::Some(v) => Option::Some(Clone::clone(v)),
                                Option::None => Option::None,
                            },
                        )
                        .bind(
                            match &self.project {
                                Option::Some(v) => Option::Some(Clone::clone(v)),
                                Option::None => Option::None,
                            },
                        )
                        .bind(
                            match &self.target_summary {
                                Option::Some(v) => Option::Some(Clone::clone(v)),
                                Option::None => Option::None,
                            },
                        )
                        .bind(
                            match &self.detail_preview {
                                Option::Some(v) => Option::Some(Clone::clone(v)),
                                Option::None => Option::None,
                            },
                        )
                        .bind(
                            match &self.parallel_group {
                                Option::Some(v) => Option::Some(Clone::clone(v)),
                                Option::None => Option::None,
                            },
                        )
                        .bind(Clone::clone(&self.scope))
                        .bind(Clone::clone(&self.turn_id))
                        .bind(Clone::clone(&self.limit))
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
