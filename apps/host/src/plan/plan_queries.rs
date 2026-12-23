// Written by `reylo generate:rust-sqlx` from src/plan/queries: edit the queries and run it again, never this file.

pub mod add_plan_index_failure {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/add_plan_index_failure.sql"),
        "INSERT INTO plan_index_failures (request_id)\nVALUES (:request_id)\n"),
        "add_plan_index_failure.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO plan_index_failures (request_id)\nVALUES (?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub request_id: &'a str,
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
                    .bind(Clone::clone(&self.request_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod answer_profile {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/answer_profile.sql"),
        "SELECT configuration\nFROM agents_profiles\nWHERE profile_id = :profile_id\n"),
        "answer_profile.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT configuration\nFROM agents_profiles\nWHERE profile_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub profile_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub configuration: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { configuration: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.profile_id))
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
pub mod answer_selection {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/answer_selection.sql"),
        "SELECT selection_json\nFROM plan_answer_selections\nWHERE request_id = :request_id\n"),
        "answer_selection.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT selection_json\nFROM plan_answer_selections\nWHERE request_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub request_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub selection_json: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { selection_json: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.request_id))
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
pub mod append_exploration {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/append_exploration.sql"),
        "UPDATE explorations\nSET findings_text = findings_text || :chunk\nWHERE exploration_id = :exploration_id AND status = 'running'\n"),
        "append_exploration.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE explorations\nSET findings_text = findings_text || ?\nWHERE exploration_id = ? AND status = 'running'\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub chunk: &'a str,
        pub exploration_id: &'a str,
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
                    .bind(Clone::clone(&self.chunk))
                    .bind(Clone::clone(&self.exploration_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod append_plan_turn {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/append_plan_turn.sql"),
        "UPDATE plan_turns\nSET assistant_text = assistant_text || :chunk\nWHERE request_id = :request_id AND status = 'running'\n"),
        "append_plan_turn.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE plan_turns\nSET assistant_text = assistant_text || ?\nWHERE request_id = ? AND status = 'running'\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub chunk: &'a str,
        pub request_id: &'a str,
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
                    .bind(Clone::clone(&self.chunk))
                    .bind(Clone::clone(&self.request_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod captain_position_to_advance {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/captain_position_to_advance.sql"),
        "SELECT position, prior_state, delivery\nFROM captain_attempts\nWHERE logical_id = :request_id AND position IS NOT NULL\n"),
        "captain_position_to_advance.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT position, prior_state, delivery\nFROM captain_attempts\nWHERE logical_id = ? AND position IS NOT NULL\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub request_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub position: String,
        pub prior_state: Option<String>,
        pub delivery: Option<String>,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 2)?;
        Result::Ok(Row {
            position: __reylo_0,
            prior_state: __reylo_1,
            delivery: __reylo_2,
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
                        .bind(Clone::clone(&self.request_id))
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
pub mod clear_plan_checkpoints {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/clear_plan_checkpoints.sql"),
        "DELETE FROM plan_native_checkpoints\n"),
        "clear_plan_checkpoints.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "DELETE FROM plan_native_checkpoints\n";
    #[derive(Debug, Clone)]
    pub struct Params;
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
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod exploration_detail {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/exploration_detail.sql"),
        "SELECT exploration_id, request_id, status, findings_text, error_code, error_project_id,\n       EXISTS (\n         SELECT 1 FROM plan_index_failures f WHERE f.request_id = e.request_id\n       ) AS index_unavailable\nFROM explorations e\nWHERE exploration_id = :exploration_id\n"),
        "exploration_detail.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT exploration_id, request_id, status, findings_text, error_code, error_project_id,\n       EXISTS (\n         SELECT 1 FROM plan_index_failures f WHERE f.request_id = e.request_id\n       ) AS index_unavailable\nFROM explorations e\nWHERE exploration_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub exploration_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub exploration_id: String,
        pub request_id: String,
        pub status: String,
        pub findings_text: String,
        pub error_code: Option<String>,
        pub error_project_id: Option<String>,
        pub index_unavailable: bool,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        let __reylo_3 = reylo::sqlx::Row::try_get::<String, _>(row, 3)?;
        let __reylo_4 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 4)?;
        let __reylo_5 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<bool, _>(row, 6)?;
        Result::Ok(Row {
            exploration_id: __reylo_0,
            request_id: __reylo_1,
            status: __reylo_2,
            findings_text: __reylo_3,
            error_code: __reylo_4,
            error_project_id: __reylo_5,
            index_unavailable: __reylo_6,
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
                        .bind(Clone::clone(&self.exploration_id))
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
pub mod exploration_for_turn {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/exploration_for_turn.sql"),
        "SELECT exploration_id\nFROM explorations\nWHERE request_id = :request_id\n"),
        "exploration_for_turn.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT exploration_id\nFROM explorations\nWHERE request_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub request_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub exploration_id: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { exploration_id: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.request_id))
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
pub mod exploration_scope {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/exploration_scope.sql"),
        "SELECT project_id, name, commit_id\nFROM exploration_projects\nWHERE exploration_id = :exploration_id\nORDER BY project_id\n"),
        "exploration_scope.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT project_id, name, commit_id\nFROM exploration_projects\nWHERE exploration_id = ?\nORDER BY project_id\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub exploration_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub project_id: String,
        pub name: String,
        pub commit_id: Option<String>,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 2)?;
        Result::Ok(Row {
            project_id: __reylo_0,
            name: __reylo_1,
            commit_id: __reylo_2,
        })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Vec<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                .bind(Clone::clone(&self.exploration_id))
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
                    .bind(Clone::clone(&self.exploration_id))
                    .fetch(db),
                __reylo_decode,
            )
        }
    }
}
pub mod find_project_by_common_dir {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/find_project_by_common_dir.sql"),
        "SELECT project_id, name, root_path\nFROM projects\nWHERE common_dir = :common_dir\n"),
        "find_project_by_common_dir.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT project_id, name, root_path\nFROM projects\nWHERE common_dir = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub common_dir: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub project_id: String,
        pub name: String,
        pub root_path: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        Result::Ok(Row {
            project_id: __reylo_0,
            name: __reylo_1,
            root_path: __reylo_2,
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
                        .bind(Clone::clone(&self.common_dir))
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
pub mod finish_exploration {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/finish_exploration.sql"),
        "UPDATE explorations\nSET status = :status, error_code = :error_code, error_project_id = :error_project_id\nWHERE exploration_id = :exploration_id AND status = 'running'\n"),
        "finish_exploration.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE explorations\nSET status = ?, error_code = ?, error_project_id = ?\nWHERE exploration_id = ? AND status = 'running'\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub status: &'a str,
        pub error_code: Option<&'a str>,
        pub error_project_id: Option<&'a str>,
        pub exploration_id: &'a str,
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
                        match &self.error_code {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(
                        match &self.error_project_id {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.exploration_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod finish_plan_activity {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/finish_plan_activity.sql"),
        "UPDATE conversation_tool_calls\nSET ended_ms = MAX(started_ms, :ended_ms)\nWHERE scope = 'plan' AND turn_id = :turn_id AND ended_ms IS NULL\n"),
        "finish_plan_activity.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE conversation_tool_calls\nSET ended_ms = MAX(started_ms, ?)\nWHERE scope = 'plan' AND turn_id = ? AND ended_ms IS NULL\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub ended_ms: i64,
        pub turn_id: &'a str,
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
                    .bind(Clone::clone(&self.ended_ms))
                    .bind(Clone::clone(&self.turn_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod finish_plan_turn {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/finish_plan_turn.sql"),
        "UPDATE plan_turns\nSET status = :status, error_code = :error_code, error_project_id = :error_project_id\nWHERE request_id = :request_id AND status = 'running'\n"),
        "finish_plan_turn.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE plan_turns\nSET status = ?, error_code = ?, error_project_id = ?\nWHERE request_id = ? AND status = 'running'\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub status: &'a str,
        pub error_code: Option<&'a str>,
        pub error_project_id: Option<&'a str>,
        pub request_id: &'a str,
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
                        match &self.error_code {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(
                        match &self.error_project_id {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.request_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod get_plan_project_name {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_plan_project_name.sql"),
        "SELECT name FROM projects WHERE project_id = :project_id\n"),
        "get_plan_project_name.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT name FROM projects WHERE project_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub project_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub name: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { name: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.project_id))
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
pub mod get_plan_turn {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_plan_turn.sql"),
        "SELECT t.request_id, t.status, t.user_text, t.assistant_text, t.error_code, t.error_project_id,\n       e.exploration_id,\n       CASE WHEN s.explicit = 1 THEN s.selection_json END AS selection_json,\n       COALESCE(a.attempt_id, t.request_id) AS operation_id,\n       EXISTS(SELECT 1 FROM plan_index_failures f WHERE f.request_id = t.request_id) AS index_unavailable\nFROM plan_turns t\nLEFT JOIN explorations e USING(request_id)\nLEFT JOIN plan_answer_selections s USING(request_id)\nLEFT JOIN captain_attempts a ON a.logical_id = t.request_id\nWHERE t.request_id = :request_id\n"),
        "get_plan_turn.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT t.request_id, t.status, t.user_text, t.assistant_text, t.error_code, t.error_project_id,\n       e.exploration_id,\n       CASE WHEN s.explicit = 1 THEN s.selection_json END AS selection_json,\n       COALESCE(a.attempt_id, t.request_id) AS operation_id,\n       EXISTS(SELECT 1 FROM plan_index_failures f WHERE f.request_id = t.request_id) AS index_unavailable\nFROM plan_turns t\nLEFT JOIN explorations e USING(request_id)\nLEFT JOIN plan_answer_selections s USING(request_id)\nLEFT JOIN captain_attempts a ON a.logical_id = t.request_id\nWHERE t.request_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub request_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub request_id: String,
        pub status: String,
        pub user_text: String,
        pub assistant_text: String,
        pub error_code: Option<String>,
        pub error_project_id: Option<String>,
        pub exploration_id: Option<String>,
        pub selection_json: Option<String>,
        pub operation_id: String,
        pub index_unavailable: bool,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        let __reylo_3 = reylo::sqlx::Row::try_get::<String, _>(row, 3)?;
        let __reylo_4 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 4)?;
        let __reylo_5 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 6)?;
        let __reylo_7 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 7)?;
        let __reylo_8 = reylo::sqlx::Row::try_get::<String, _>(row, 8)?;
        let __reylo_9 = reylo::sqlx::Row::try_get::<bool, _>(row, 9)?;
        Result::Ok(Row {
            request_id: __reylo_0,
            status: __reylo_1,
            user_text: __reylo_2,
            assistant_text: __reylo_3,
            error_code: __reylo_4,
            error_project_id: __reylo_5,
            exploration_id: __reylo_6,
            selection_json: __reylo_7,
            operation_id: __reylo_8,
            index_unavailable: __reylo_9,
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
                        .bind(Clone::clone(&self.request_id))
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
pub mod insert_captain_attempt {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/insert_captain_attempt.sql"),
        "INSERT INTO captain_attempts (logical_id, attempt_id)\nVALUES (:request_id, :request_id)\n"),
        "insert_captain_attempt.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO captain_attempts (logical_id, attempt_id)\nVALUES (?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub request_id: &'a str,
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
                    .bind(Clone::clone(&self.request_id))
                    .bind(Clone::clone(&self.request_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod insert_exploration {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/insert_exploration.sql"),
        "INSERT INTO explorations (exploration_id, request_id, status)\nVALUES (:exploration_id, :request_id, 'running')\n"),
        "insert_exploration.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO explorations (exploration_id, request_id, status)\nVALUES (?, ?, 'running')\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub exploration_id: &'a str,
        pub request_id: &'a str,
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
                    .bind(Clone::clone(&self.exploration_id))
                    .bind(Clone::clone(&self.request_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod insert_exploration_project {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/insert_exploration_project.sql"),
        "INSERT INTO exploration_projects (exploration_id, project_id, name)\nVALUES (:exploration_id, :project_id, :name)\n"),
        "insert_exploration_project.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO exploration_projects (exploration_id, project_id, name)\nVALUES (?, ?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub exploration_id: &'a str,
        pub project_id: &'a str,
        pub name: &'a str,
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
                    .bind(Clone::clone(&self.exploration_id))
                    .bind(Clone::clone(&self.project_id))
                    .bind(Clone::clone(&self.name))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod insert_plan_answer_selection {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/insert_plan_answer_selection.sql"),
        "INSERT INTO plan_answer_selections (request_id, selection_json, configured, explicit)\nVALUES (:request_id, :selection_json, :configured, :explicit)\n"),
        "insert_plan_answer_selection.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO plan_answer_selections (request_id, selection_json, configured, explicit)\nVALUES (?, ?, ?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub request_id: &'a str,
        pub selection_json: &'a str,
        pub configured: i64,
        pub explicit: i64,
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
                    .bind(Clone::clone(&self.request_id))
                    .bind(Clone::clone(&self.selection_json))
                    .bind(Clone::clone(&self.configured))
                    .bind(Clone::clone(&self.explicit))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod insert_plan_turn {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/insert_plan_turn.sql"),
        "INSERT INTO plan_turns (request_id, status, user_text)\nVALUES (:request_id, 'running', :user_text)\n"),
        "insert_plan_turn.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO plan_turns (request_id, status, user_text)\nVALUES (?, 'running', ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub request_id: &'a str,
        pub user_text: &'a str,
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
                    .bind(Clone::clone(&self.request_id))
                    .bind(Clone::clone(&self.user_text))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod insert_project {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/insert_project.sql"),
        "INSERT INTO projects (project_id, name, root_path, common_dir)\nVALUES (:project_id, :name, :root_path, :common_dir)\n"),
        "insert_project.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO projects (project_id, name, root_path, common_dir)\nVALUES (?, ?, ?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub project_id: &'a str,
        pub name: &'a str,
        pub root_path: &'a str,
        pub common_dir: &'a str,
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
                    .bind(Clone::clone(&self.project_id))
                    .bind(Clone::clone(&self.name))
                    .bind(Clone::clone(&self.root_path))
                    .bind(Clone::clone(&self.common_dir))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod last_plan_checkpoint {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/last_plan_checkpoint.sql"),
        "-- The checkpoint must belong to the newest completed global exchange.\nSELECT n.checkpoint, s.selection_json, COALESCE(s.configured, 0) AS configured\nFROM plan_native_checkpoints n\nLEFT JOIN plan_answer_selections s USING(request_id)\nWHERE n.request_id = (\n  SELECT t.request_id\n  FROM plan_turns t\n  WHERE t.status = 'completed'\n    AND NOT EXISTS (SELECT 1 FROM explorations e WHERE e.request_id = t.request_id)\n  ORDER BY t.sequence DESC\n  LIMIT 1\n)\n"),
        "last_plan_checkpoint.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "-- The checkpoint must belong to the newest completed global exchange.\nSELECT n.checkpoint, s.selection_json, COALESCE(s.configured, 0) AS configured\nFROM plan_native_checkpoints n\nLEFT JOIN plan_answer_selections s USING(request_id)\nWHERE n.request_id = (\n  SELECT t.request_id\n  FROM plan_turns t\n  WHERE t.status = 'completed'\n    AND NOT EXISTS (SELECT 1 FROM explorations e WHERE e.request_id = t.request_id)\n  ORDER BY t.sequence DESC\n  LIMIT 1\n)\n";
    /// The checkpoint must belong to the newest completed global exchange.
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
        pub checkpoint: String,
        pub selection_json: Option<String>,
        pub configured: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<i64, _>(row, 2)?;
        Result::Ok(Row {
            checkpoint: __reylo_0,
            selection_json: __reylo_1,
            configured: __reylo_2,
        })
    }
    impl Params {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL).fetch(db),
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
pub mod list_plan_turns {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/list_plan_turns.sql"),
        "SELECT t.request_id, t.status, t.user_text, t.assistant_text, t.error_code, t.error_project_id,\n       e.exploration_id,\n       CASE WHEN s.explicit = 1 THEN s.selection_json END AS selection_json,\n       COALESCE(a.attempt_id, t.request_id) AS operation_id,\n       EXISTS(SELECT 1 FROM plan_index_failures f WHERE f.request_id = t.request_id) AS index_unavailable\nFROM plan_turns t\nLEFT JOIN explorations e USING(request_id)\nLEFT JOIN plan_answer_selections s USING(request_id)\nLEFT JOIN captain_attempts a ON a.logical_id = t.request_id\nORDER BY t.sequence\n"),
        "list_plan_turns.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT t.request_id, t.status, t.user_text, t.assistant_text, t.error_code, t.error_project_id,\n       e.exploration_id,\n       CASE WHEN s.explicit = 1 THEN s.selection_json END AS selection_json,\n       COALESCE(a.attempt_id, t.request_id) AS operation_id,\n       EXISTS(SELECT 1 FROM plan_index_failures f WHERE f.request_id = t.request_id) AS index_unavailable\nFROM plan_turns t\nLEFT JOIN explorations e USING(request_id)\nLEFT JOIN plan_answer_selections s USING(request_id)\nLEFT JOIN captain_attempts a ON a.logical_id = t.request_id\nORDER BY t.sequence\n";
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
        pub request_id: String,
        pub status: String,
        pub user_text: String,
        pub assistant_text: String,
        pub error_code: Option<String>,
        pub error_project_id: Option<String>,
        pub exploration_id: Option<String>,
        pub selection_json: Option<String>,
        pub operation_id: String,
        pub index_unavailable: bool,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        let __reylo_3 = reylo::sqlx::Row::try_get::<String, _>(row, 3)?;
        let __reylo_4 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 4)?;
        let __reylo_5 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 6)?;
        let __reylo_7 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 7)?;
        let __reylo_8 = reylo::sqlx::Row::try_get::<String, _>(row, 8)?;
        let __reylo_9 = reylo::sqlx::Row::try_get::<bool, _>(row, 9)?;
        Result::Ok(Row {
            request_id: __reylo_0,
            status: __reylo_1,
            user_text: __reylo_2,
            assistant_text: __reylo_3,
            error_code: __reylo_4,
            error_project_id: __reylo_5,
            exploration_id: __reylo_6,
            selection_json: __reylo_7,
            operation_id: __reylo_8,
            index_unavailable: __reylo_9,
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
pub mod list_projects {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/list_projects.sql"),
        "SELECT project_id, name, root_path\nFROM projects\nORDER BY rowid\n"),
        "list_projects.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT project_id, name, root_path\nFROM projects\nORDER BY rowid\n";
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
        pub project_id: String,
        pub name: String,
        pub root_path: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        Result::Ok(Row {
            project_id: __reylo_0,
            name: __reylo_1,
            root_path: __reylo_2,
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
pub mod physical_captain_attempt {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/physical_captain_attempt.sql"),
        "SELECT attempt_id\nFROM captain_attempts\nWHERE logical_id = :request_id\n"),
        "physical_captain_attempt.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT attempt_id\nFROM captain_attempts\nWHERE logical_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub request_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub attempt_id: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { attempt_id: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.request_id))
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
pub mod pin_exploration_project {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/pin_exploration_project.sql"),
        "UPDATE exploration_projects\nSET commit_id = :commit_id\nWHERE project_id = :project_id\n  AND (\n    commit_id IS NULL\n    OR (commit_id = :commit_id AND EXISTS (\n      SELECT 1 FROM captain_attempts\n      WHERE logical_id = :request_id AND prior_proof IS NOT NULL\n    ))\n  )\n  AND exploration_id = (\n    SELECT exploration_id FROM explorations\n    WHERE request_id = :request_id AND status = 'running'\n  )\n"),
        "pin_exploration_project.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE exploration_projects\nSET commit_id = ?\nWHERE project_id = ?\n  AND (\n    commit_id IS NULL\n    OR (commit_id = ? AND EXISTS (\n      SELECT 1 FROM captain_attempts\n      WHERE logical_id = ? AND prior_proof IS NOT NULL\n    ))\n  )\n  AND exploration_id = (\n    SELECT exploration_id FROM explorations\n    WHERE request_id = ? AND status = 'running'\n  )\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub commit_id: &'a str,
        pub project_id: &'a str,
        pub request_id: &'a str,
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
                    .bind(Clone::clone(&self.commit_id))
                    .bind(Clone::clone(&self.project_id))
                    .bind(Clone::clone(&self.commit_id))
                    .bind(Clone::clone(&self.request_id))
                    .bind(Clone::clone(&self.request_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod plan_context {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/plan_context.sql"),
        "-- Reuse the recorded Project scope of each exchange when available.\nWITH visible AS (\n  SELECT project_id\n  FROM projects p\n  WHERE NOT EXISTS (\n    SELECT 1 FROM explorations WHERE request_id = :current_id\n  ) OR EXISTS (\n    SELECT 1\n    FROM exploration_projects x JOIN explorations e USING(exploration_id)\n    WHERE e.request_id = :current_id AND x.project_id = p.project_id\n  )\n)\nSELECT t.user_text, t.assistant_text\nFROM plan_turns t\nLEFT JOIN captain_attempts a ON a.logical_id = t.request_id\nWHERE t.status = 'completed' AND (\n  (a.position IS NOT NULL AND NOT EXISTS (\n    SELECT 1 FROM json_each(a.project_ids)\n    WHERE value NOT IN (SELECT project_id FROM visible)\n  )) OR (a.position IS NULL AND (\n    NOT EXISTS (SELECT 1 FROM explorations WHERE request_id = :current_id)\n    OR (EXISTS (SELECT 1 FROM explorations WHERE request_id = t.request_id) AND NOT EXISTS (\n      SELECT 1\n      FROM explorations e JOIN exploration_projects x USING(exploration_id)\n      WHERE e.request_id = t.request_id AND x.project_id NOT IN (SELECT project_id FROM visible)\n    ))\n  ))\n)\nORDER BY t.sequence DESC\n"),
        "plan_context.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "-- Reuse the recorded Project scope of each exchange when available.\nWITH visible AS (\n  SELECT project_id\n  FROM projects p\n  WHERE NOT EXISTS (\n    SELECT 1 FROM explorations WHERE request_id = ?\n  ) OR EXISTS (\n    SELECT 1\n    FROM exploration_projects x JOIN explorations e USING(exploration_id)\n    WHERE e.request_id = ? AND x.project_id = p.project_id\n  )\n)\nSELECT t.user_text, t.assistant_text\nFROM plan_turns t\nLEFT JOIN captain_attempts a ON a.logical_id = t.request_id\nWHERE t.status = 'completed' AND (\n  (a.position IS NOT NULL AND NOT EXISTS (\n    SELECT 1 FROM json_each(a.project_ids)\n    WHERE value NOT IN (SELECT project_id FROM visible)\n  )) OR (a.position IS NULL AND (\n    NOT EXISTS (SELECT 1 FROM explorations WHERE request_id = ?)\n    OR (EXISTS (SELECT 1 FROM explorations WHERE request_id = t.request_id) AND NOT EXISTS (\n      SELECT 1\n      FROM explorations e JOIN exploration_projects x USING(exploration_id)\n      WHERE e.request_id = t.request_id AND x.project_id NOT IN (SELECT project_id FROM visible)\n    ))\n  ))\n)\nORDER BY t.sequence DESC\n";
    /// Reuse the recorded Project scope of each exchange when available.
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub current_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub user_text: String,
        pub assistant_text: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        Result::Ok(Row {
            user_text: __reylo_0,
            assistant_text: __reylo_1,
        })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Vec<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                .bind(Clone::clone(&self.current_id))
                .bind(Clone::clone(&self.current_id))
                .bind(Clone::clone(&self.current_id))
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
                    .bind(Clone::clone(&self.current_id))
                    .bind(Clone::clone(&self.current_id))
                    .bind(Clone::clone(&self.current_id))
                    .fetch(db),
                __reylo_decode,
            )
        }
    }
}
pub mod plan_is_running {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/plan_is_running.sql"),
        "SELECT EXISTS(SELECT 1 FROM plan_turns WHERE status = 'running') AS running\n"),
        "plan_is_running.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT EXISTS(SELECT 1 FROM plan_turns WHERE status = 'running') AS running\n";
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
        pub running: bool,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<bool, _>(row, 0)?;
        Result::Ok(Row { running: __reylo_0 })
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
pub mod project_location {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/project_location.sql"),
        "SELECT root_path, common_dir\nFROM projects\nWHERE project_id = :project_id\n"),
        "project_location.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT root_path, common_dir\nFROM projects\nWHERE project_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub project_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub root_path: String,
        pub common_dir: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        Result::Ok(Row {
            root_path: __reylo_0,
            common_dir: __reylo_1,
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
                        .bind(Clone::clone(&self.project_id))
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
pub mod recover_explorations {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/recover_explorations.sql"),
        "UPDATE explorations\nSET status = 'interrupted', error_code = 'host_interrupted'\nWHERE status = 'running'\n"),
        "recover_explorations.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE explorations\nSET status = 'interrupted', error_code = 'host_interrupted'\nWHERE status = 'running'\n";
    #[derive(Debug, Clone)]
    pub struct Params;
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
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod recover_plan_turns {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/recover_plan_turns.sql"),
        "UPDATE plan_turns\nSET status = 'interrupted', error_code = 'host_interrupted'\nWHERE status = 'running'\n"),
        "recover_plan_turns.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE plan_turns\nSET status = 'interrupted', error_code = 'host_interrupted'\nWHERE status = 'running'\n";
    #[derive(Debug, Clone)]
    pub struct Params;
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
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod save_captain_position {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/save_captain_position.sql"),
        "INSERT INTO captain_session_position (request_id, position, state)\nVALUES (:request_id, :position, :state)\n"),
        "save_captain_position.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO captain_session_position (request_id, position, state)\nVALUES (?, ?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub request_id: &'a str,
        pub position: &'a str,
        pub state: &'a str,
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
                    .bind(Clone::clone(&self.request_id))
                    .bind(Clone::clone(&self.position))
                    .bind(Clone::clone(&self.state))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod save_captain_witness {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/save_captain_witness.sql"),
        "UPDATE captain_attempts\nSET proof = :proof\nWHERE logical_id = :request_id AND position IS NOT NULL\n"),
        "save_captain_witness.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE captain_attempts\nSET proof = ?\nWHERE logical_id = ? AND position IS NOT NULL\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub proof: Option<&'a str>,
        pub request_id: &'a str,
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
                        match &self.proof {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.request_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod save_plan_checkpoint {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/save_plan_checkpoint.sql"),
        "INSERT INTO plan_native_checkpoints (request_id, checkpoint)\nVALUES (:request_id, :checkpoint)\n"),
        "save_plan_checkpoint.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO plan_native_checkpoints (request_id, checkpoint)\nVALUES (?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub request_id: &'a str,
        pub checkpoint: &'a str,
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
                    .bind(Clone::clone(&self.request_id))
                    .bind(Clone::clone(&self.checkpoint))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod save_plan_proposal {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/save_plan_proposal.sql"),
        "INSERT INTO toolkit_plan_decisions (request_id, proposal)\nVALUES (:request_id, :proposal)\n"),
        "save_plan_proposal.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO toolkit_plan_decisions (request_id, proposal)\nVALUES (?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub request_id: &'a str,
        pub proposal: &'a str,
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
                    .bind(Clone::clone(&self.request_id))
                    .bind(Clone::clone(&self.proposal))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod seed_captain_identity {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/seed_captain_identity.sql"),
        "INSERT OR IGNORE INTO captain_identity (singleton, mission_id)\nVALUES (1, :mission_id)\n"),
        "seed_captain_identity.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT OR IGNORE INTO captain_identity (singleton, mission_id)\nVALUES (1, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub mission_id: &'a str,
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
                    .bind(Clone::clone(&self.mission_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod skip_mission_preparation {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/skip_mission_preparation.sql"),
        "INSERT INTO mission_preparations (request_id, state)\nVALUES (:request_id, 'skipped')\n"),
        "skip_mission_preparation.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO mission_preparations (request_id, state)\nVALUES (?, 'skipped')\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub request_id: Option<&'a str>,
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
                        match &self.request_id {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
