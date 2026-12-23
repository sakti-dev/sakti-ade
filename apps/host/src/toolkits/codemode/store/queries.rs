// Written by `reylo generate:rust-sqlx` from src/toolkits/codemode/store/queries: edit the queries and run it again, never this file.

pub mod attach_bash_receipt {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/attach_bash_receipt.sql"),
        "UPDATE conversation_tool_calls SET detail_preview = :preview\nWHERE scope = :scope AND turn_id = :turn_id AND ordinal = :ordinal\n  AND parent_script_id = :script_id AND name = 'bash' AND failed IS NULL AND ended_ms IS NULL\n  AND EXISTS (\n      SELECT 1 FROM codemode_runs WHERE script_id = :script_id AND scope = :scope\n        AND turn_id = :turn_id AND conversation_id = :conversation_id AND status = 'running'\n  )\n"),
        "attach_bash_receipt.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE conversation_tool_calls SET detail_preview = ?\nWHERE scope = ? AND turn_id = ? AND ordinal = ?\n  AND parent_script_id = ? AND name = 'bash' AND failed IS NULL AND ended_ms IS NULL\n  AND EXISTS (\n      SELECT 1 FROM codemode_runs WHERE script_id = ? AND scope = ?\n        AND turn_id = ? AND conversation_id = ? AND status = 'running'\n  )\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub preview: Option<&'a str>,
        pub scope: &'a str,
        pub turn_id: &'a str,
        pub ordinal: i64,
        pub script_id: &'a str,
        pub conversation_id: &'a str,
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
                        match &self.preview {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.turn_id))
                    .bind(Clone::clone(&self.ordinal))
                    .bind(Clone::clone(&self.script_id))
                    .bind(Clone::clone(&self.script_id))
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.turn_id))
                    .bind(Clone::clone(&self.conversation_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod count_bash_outputs {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/count_bash_outputs.sql"),
        "SELECT COUNT(*) AS total FROM codemode_bash_output\n"),
        "count_bash_outputs.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT COUNT(*) AS total FROM codemode_bash_output\n";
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
        pub total: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<i64, _>(row, 0)?;
        Result::Ok(Row { total: __reylo_0 })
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
pub mod count_store_bytes {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/count_store_bytes.sql"),
        "SELECT COALESCE(SUM(length(CAST(key AS BLOB)) + length(CAST(value_json AS BLOB))), 0) AS bytes\nFROM codemode_store WHERE scope = :scope AND conversation_id = :conversation_id\n"),
        "count_store_bytes.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT COALESCE(SUM(length(CAST(key AS BLOB)) + length(CAST(value_json AS BLOB))), 0) AS bytes\nFROM codemode_store WHERE scope = ? AND conversation_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub conversation_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub bytes: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<i64, _>(row, 0)?;
        Result::Ok(Row { bytes: __reylo_0 })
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
                            .bind(Clone::clone(&self.conversation_id))
                            .fetch(db),
                        SQL,
                    )
                    .await?,
            )
        }
    }
}
pub mod delete_store_value {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/delete_store_value.sql"),
        "DELETE FROM codemode_store\nWHERE scope = :scope AND conversation_id = :conversation_id AND key = :key\n"),
        "delete_store_value.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "DELETE FROM codemode_store\nWHERE scope = ? AND conversation_id = ? AND key = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub conversation_id: &'a str,
        pub key: &'a str,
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
                    .bind(Clone::clone(&self.conversation_id))
                    .bind(Clone::clone(&self.key))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod finish_run {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/finish_run.sql"),
        "UPDATE codemode_runs\nSET status = :status, console_output = :console_output, return_preview = :return_preview,\n    error_message = :error_message, error_line = :error_line, overflow_artifact_id = :overflow_artifact_id,\n    ended_ms = MAX(started_ms, :ended_ms::integer), paused_line = NULL\nWHERE script_id = :script_id AND status = 'running'\n"),
        "finish_run.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE codemode_runs\nSET status = ?, console_output = ?, return_preview = ?,\n    error_message = ?, error_line = ?, overflow_artifact_id = ?,\n    ended_ms = MAX(started_ms, CAST(? AS INTEGER)), paused_line = NULL\nWHERE script_id = ? AND status = 'running'\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub status: &'a str,
        pub console_output: Option<&'a str>,
        pub return_preview: Option<&'a str>,
        pub error_message: Option<&'a str>,
        pub error_line: Option<i64>,
        pub overflow_artifact_id: Option<&'a str>,
        pub ended_ms: i64,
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
                    .bind(Clone::clone(&self.status))
                    .bind(
                        match &self.console_output {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(
                        match &self.return_preview {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(
                        match &self.error_message {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(
                        match &self.error_line {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(
                        match &self.overflow_artifact_id {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.ended_ms))
                    .bind(Clone::clone(&self.script_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod get_bash_output {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_bash_output.sql"),
        "SELECT conversation_id, turn_id, script_id, ordinal, project_id, root_path, cwd_path,\n       root_identity, cwd_identity, command, state, exit_code, truncated, file_identity, total_bytes\nFROM codemode_bash_output\nWHERE scope = :scope AND conversation_id = :conversation_id AND id = :id AND state != 'writing'\n"),
        "get_bash_output.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT conversation_id, turn_id, script_id, ordinal, project_id, root_path, cwd_path,\n       root_identity, cwd_identity, command, state, exit_code, truncated, file_identity, total_bytes\nFROM codemode_bash_output\nWHERE scope = ? AND conversation_id = ? AND id = ? AND state != 'writing'\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub conversation_id: &'a str,
        pub id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub conversation_id: String,
        pub turn_id: String,
        pub script_id: String,
        pub ordinal: i64,
        pub project_id: String,
        pub root_path: Vec<u8>,
        pub cwd_path: Vec<u8>,
        pub root_identity: Vec<u8>,
        pub cwd_identity: Vec<u8>,
        pub command: String,
        pub state: String,
        pub exit_code: Option<i64>,
        pub truncated: i64,
        pub file_identity: Vec<u8>,
        pub total_bytes: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        let __reylo_3 = reylo::sqlx::Row::try_get::<i64, _>(row, 3)?;
        let __reylo_4 = reylo::sqlx::Row::try_get::<String, _>(row, 4)?;
        let __reylo_5 = reylo::sqlx::Row::try_get::<Vec<u8>, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<Vec<u8>, _>(row, 6)?;
        let __reylo_7 = reylo::sqlx::Row::try_get::<Vec<u8>, _>(row, 7)?;
        let __reylo_8 = reylo::sqlx::Row::try_get::<Vec<u8>, _>(row, 8)?;
        let __reylo_9 = reylo::sqlx::Row::try_get::<String, _>(row, 9)?;
        let __reylo_10 = reylo::sqlx::Row::try_get::<String, _>(row, 10)?;
        let __reylo_11 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 11)?;
        let __reylo_12 = reylo::sqlx::Row::try_get::<i64, _>(row, 12)?;
        let __reylo_13 = reylo::sqlx::Row::try_get::<Vec<u8>, _>(row, 13)?;
        let __reylo_14 = reylo::sqlx::Row::try_get::<i64, _>(row, 14)?;
        Result::Ok(Row {
            conversation_id: __reylo_0,
            turn_id: __reylo_1,
            script_id: __reylo_2,
            ordinal: __reylo_3,
            project_id: __reylo_4,
            root_path: __reylo_5,
            cwd_path: __reylo_6,
            root_identity: __reylo_7,
            cwd_identity: __reylo_8,
            command: __reylo_9,
            state: __reylo_10,
            exit_code: __reylo_11,
            truncated: __reylo_12,
            file_identity: __reylo_13,
            total_bytes: __reylo_14,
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
                        .bind(Clone::clone(&self.conversation_id))
                        .bind(Clone::clone(&self.id))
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
pub mod get_overflow_receipt {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_overflow_receipt.sql"),
        "SELECT relative_path, total_bytes\nFROM codemode_overflow_artifacts\nWHERE artifact_id = :artifact_id\n"),
        "get_overflow_receipt.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT relative_path, total_bytes\nFROM codemode_overflow_artifacts\nWHERE artifact_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub artifact_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub relative_path: String,
        pub total_bytes: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<i64, _>(row, 1)?;
        Result::Ok(Row {
            relative_path: __reylo_0,
            total_bytes: __reylo_1,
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
                        .bind(Clone::clone(&self.artifact_id))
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
pub mod get_run_summary {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_run_summary.sql"),
        "SELECT script_id, line_count, status, ended_ms - started_ms AS duration_ms,\n       code, console_output, return_preview, error_message, error_line, paused_line, overflow_artifact_id\nFROM codemode_runs WHERE script_id = :script_id\n"),
        "get_run_summary.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT script_id, line_count, status, ended_ms - started_ms AS duration_ms,\n       code, console_output, return_preview, error_message, error_line, paused_line, overflow_artifact_id\nFROM codemode_runs WHERE script_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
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
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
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
pub mod identify_bash_output {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/identify_bash_output.sql"),
        "UPDATE codemode_bash_output SET file_identity = :file_identity WHERE id = :id\n"),
        "identify_bash_output.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE codemode_bash_output SET file_identity = ? WHERE id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub file_identity: Vec<u8>,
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
                    .bind(Clone::clone(&self.file_identity))
                    .bind(Clone::clone(&self.id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod insert_overflow_receipt {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/insert_overflow_receipt.sql"),
        "INSERT INTO codemode_overflow_artifacts(artifact_id, scope, conversation_id, turn_id, script_id, relative_path, total_bytes, created_ms)\nVALUES (:artifact_id, :scope, :conversation_id, :turn_id, :script_id, :relative_path, :total_bytes, :created_ms)\n"),
        "insert_overflow_receipt.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO codemode_overflow_artifacts(artifact_id, scope, conversation_id, turn_id, script_id, relative_path, total_bytes, created_ms)\nVALUES (?, ?, ?, ?, ?, ?, ?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub artifact_id: &'a str,
        pub scope: &'a str,
        pub conversation_id: &'a str,
        pub turn_id: &'a str,
        pub script_id: Option<&'a str>,
        pub relative_path: &'a str,
        pub total_bytes: i64,
        pub created_ms: i64,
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
                    .bind(Clone::clone(&self.artifact_id))
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.conversation_id))
                    .bind(Clone::clone(&self.turn_id))
                    .bind(
                        match &self.script_id {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.relative_path))
                    .bind(Clone::clone(&self.total_bytes))
                    .bind(Clone::clone(&self.created_ms))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod insert_run {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/insert_run.sql"),
        "INSERT INTO codemode_runs(script_id, scope, conversation_id, turn_id, ordinal, code, line_count, status, started_ms)\nVALUES (:script_id, :scope, :conversation_id, :turn_id, :ordinal, :code, :line_count, 'running', :started_ms)\n"),
        "insert_run.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO codemode_runs(script_id, scope, conversation_id, turn_id, ordinal, code, line_count, status, started_ms)\nVALUES (?, ?, ?, ?, ?, ?, ?, 'running', ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub script_id: &'a str,
        pub scope: &'a str,
        pub conversation_id: &'a str,
        pub turn_id: &'a str,
        pub ordinal: i64,
        pub code: &'a str,
        pub line_count: i64,
        pub started_ms: i64,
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
                    .bind(Clone::clone(&self.script_id))
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.conversation_id))
                    .bind(Clone::clone(&self.turn_id))
                    .bind(Clone::clone(&self.ordinal))
                    .bind(Clone::clone(&self.code))
                    .bind(Clone::clone(&self.line_count))
                    .bind(Clone::clone(&self.started_ms))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod list_bash_receipts {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/list_bash_receipts.sql"),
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
pub mod list_evictable_bash_outputs {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/list_evictable_bash_outputs.sql"),
        "SELECT id, file_identity FROM codemode_bash_output\nWHERE state != 'writing' ORDER BY ended_ms, id\n"),
        "list_evictable_bash_outputs.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT id, file_identity FROM codemode_bash_output\nWHERE state != 'writing' ORDER BY ended_ms, id\n";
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
        pub file_identity: Vec<u8>,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<Vec<u8>, _>(row, 1)?;
        Result::Ok(Row {
            id: __reylo_0,
            file_identity: __reylo_1,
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
pub mod load_store_snapshot {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/load_store_snapshot.sql"),
        "SELECT key, value_json FROM codemode_store\nWHERE scope = :scope AND conversation_id = :conversation_id\n"),
        "load_store_snapshot.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT key, value_json FROM codemode_store\nWHERE scope = ? AND conversation_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub conversation_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub key: String,
        pub value_json: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        Result::Ok(Row {
            key: __reylo_0,
            value_json: __reylo_1,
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
                .bind(Clone::clone(&self.conversation_id))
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
                    .bind(Clone::clone(&self.conversation_id))
                    .fetch(db),
                __reylo_decode,
            )
        }
    }
}
pub mod next_run_ordinal {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/next_run_ordinal.sql"),
        "SELECT COALESCE(MAX(ordinal), 0) + 1 AS ordinal\nFROM codemode_runs WHERE scope = :scope AND turn_id = :turn_id\n"),
        "next_run_ordinal.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT COALESCE(MAX(ordinal), 0) + 1 AS ordinal\nFROM codemode_runs WHERE scope = ? AND turn_id = ?\n";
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
pub mod remove_bash_output {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/remove_bash_output.sql"),
        "DELETE FROM codemode_bash_output WHERE id = :id\n"),
        "remove_bash_output.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "DELETE FROM codemode_bash_output WHERE id = ?\n";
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
pub mod reserve_bash_output {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/reserve_bash_output.sql"),
        "INSERT INTO codemode_bash_output(\n    id, scope, conversation_id, turn_id, script_id, ordinal, project_id, root_path, cwd_path,\n    root_identity, cwd_identity, file_identity, command, state, started_ms\n)\nVALUES (:id, :scope, :conversation_id, :turn_id, :script_id, :ordinal, :project_id,\n        :root_path, :cwd_path, :root_identity, :cwd_identity, x'', :command, 'writing', :started_ms)\nON CONFLICT(id) DO NOTHING\n"),
        "reserve_bash_output.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO codemode_bash_output(\n    id, scope, conversation_id, turn_id, script_id, ordinal, project_id, root_path, cwd_path,\n    root_identity, cwd_identity, file_identity, command, state, started_ms\n)\nVALUES (?, ?, ?, ?, ?, ?, ?,\n        ?, ?, ?, ?, x'', ?, 'writing', ?)\nON CONFLICT(id) DO NOTHING\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub id: &'a str,
        pub scope: &'a str,
        pub conversation_id: &'a str,
        pub turn_id: &'a str,
        pub script_id: &'a str,
        pub ordinal: i64,
        pub project_id: &'a str,
        pub root_path: Vec<u8>,
        pub cwd_path: Vec<u8>,
        pub root_identity: Vec<u8>,
        pub cwd_identity: Vec<u8>,
        pub command: &'a str,
        pub started_ms: i64,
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
                    .bind(Clone::clone(&self.scope))
                    .bind(Clone::clone(&self.conversation_id))
                    .bind(Clone::clone(&self.turn_id))
                    .bind(Clone::clone(&self.script_id))
                    .bind(Clone::clone(&self.ordinal))
                    .bind(Clone::clone(&self.project_id))
                    .bind(Clone::clone(&self.root_path))
                    .bind(Clone::clone(&self.cwd_path))
                    .bind(Clone::clone(&self.root_identity))
                    .bind(Clone::clone(&self.cwd_identity))
                    .bind(Clone::clone(&self.command))
                    .bind(Clone::clone(&self.started_ms))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod settle_bash_output {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/settle_bash_output.sql"),
        "UPDATE codemode_bash_output\nSET state = :state, exit_code = :exit_code, total_bytes = :total_bytes,\n    truncated = :truncated, ended_ms = MAX(started_ms, :ended_ms::integer)\nWHERE id = :id AND state = 'writing'\n"),
        "settle_bash_output.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE codemode_bash_output\nSET state = ?, exit_code = ?, total_bytes = ?,\n    truncated = ?, ended_ms = MAX(started_ms, CAST(? AS INTEGER))\nWHERE id = ? AND state = 'writing'\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub state: &'a str,
        pub exit_code: Option<i64>,
        pub total_bytes: i64,
        pub truncated: i64,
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
                    .bind(Clone::clone(&self.state))
                    .bind(
                        match &self.exit_code {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.total_bytes))
                    .bind(Clone::clone(&self.truncated))
                    .bind(Clone::clone(&self.ended_ms))
                    .bind(Clone::clone(&self.id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod write_store_value {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/write_store_value.sql"),
        "INSERT INTO codemode_store(scope, conversation_id, key, value_json, updated_ms)\nVALUES (:scope, :conversation_id, :key, :value_json, :updated_ms)\nON CONFLICT(scope, conversation_id, key) DO UPDATE\nSET value_json = excluded.value_json, updated_ms = excluded.updated_ms\n"),
        "write_store_value.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO codemode_store(scope, conversation_id, key, value_json, updated_ms)\nVALUES (?, ?, ?, ?, ?)\nON CONFLICT(scope, conversation_id, key) DO UPDATE\nSET value_json = excluded.value_json, updated_ms = excluded.updated_ms\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub scope: &'a str,
        pub conversation_id: &'a str,
        pub key: &'a str,
        pub value_json: &'a str,
        pub updated_ms: i64,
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
                    .bind(Clone::clone(&self.conversation_id))
                    .bind(Clone::clone(&self.key))
                    .bind(Clone::clone(&self.value_json))
                    .bind(Clone::clone(&self.updated_ms))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
