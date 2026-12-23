// Written by `reylo generate:rust-sqlx` from src/agents/queries: edit the queries and run it again, never this file.

pub mod agent_is_pinned {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/agent_is_pinned.sql"),
        "SELECT EXISTS (\n    SELECT 1 FROM agents_ranking WHERE agent_id = :agent_id AND pinned = 1\n) AS pinned\n"),
        "agent_is_pinned.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT EXISTS (\n    SELECT 1 FROM agents_ranking WHERE agent_id = ? AND pinned = 1\n) AS pinned\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub agent_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub pinned: bool,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<bool, _>(row, 0)?;
        Result::Ok(Row { pinned: __reylo_0 })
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
                            .bind(Clone::clone(&self.agent_id))
                            .fetch(db),
                        SQL,
                    )
                    .await?,
            )
        }
    }
}
pub mod agents_table_exists {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/agents_table_exists.sql"),
        "SELECT EXISTS (\n    SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = :name::text\n) AS installed\n"),
        "agents_table_exists.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT EXISTS (\n    SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = CAST(? AS TEXT)\n) AS installed\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub name: &'a str,
    }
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
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Row>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            __reylo_decode(
                &reylo::__private::exactly_one(
                        reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                            .bind(Clone::clone(&self.name))
                            .fetch(db),
                        SQL,
                    )
                    .await?,
            )
        }
    }
}
pub mod bump_agent_preferences_revision {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/bump_agent_preferences_revision.sql"),
        "UPDATE agents_preferences\nSET revision = revision + 1\nWHERE singleton = 1 AND revision < 4294967295\n"),
        "bump_agent_preferences_revision.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE agents_preferences\nSET revision = revision + 1\nWHERE singleton = 1 AND revision < 4294967295\n";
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
pub mod clear_agent_pins {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/clear_agent_pins.sql"),
        "UPDATE agents_ranking\nSET pinned = 0\nWHERE pinned = 1\n"),
        "clear_agent_pins.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE agents_ranking\nSET pinned = 0\nWHERE pinned = 1\n";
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
pub mod count_agent_profiles {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/count_agent_profiles.sql"),
        "SELECT count(*) AS total FROM agents_profiles\n"),
        "count_agent_profiles.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT count(*) AS total FROM agents_profiles\n";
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
pub mod delete_agent_role_preference {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/delete_agent_role_preference.sql"),
        "DELETE FROM agent_role_preferences\nWHERE role = :role\n"),
        "delete_agent_role_preference.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "DELETE FROM agent_role_preferences\nWHERE role = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub role: &'a str,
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
                    .bind(Clone::clone(&self.role))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod delete_unused_agent_rankings {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/delete_unused_agent_rankings.sql"),
        "DELETE FROM agents_ranking\nWHERE pinned = 0 AND explicit_selections = 0\n"),
        "delete_unused_agent_rankings.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "DELETE FROM agents_ranking\nWHERE pinned = 0 AND explicit_selections = 0\n";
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
pub mod disable_agent {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/disable_agent.sql"),
        "INSERT OR IGNORE INTO agents_disabled (agent_id)\nVALUES (:agent_id)\n"),
        "disable_agent.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT OR IGNORE INTO agents_disabled (agent_id)\nVALUES (?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub agent_id: &'a str,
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
                    .bind(Clone::clone(&self.agent_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod enable_agent {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/enable_agent.sql"),
        "DELETE FROM agents_disabled\nWHERE agent_id = :agent_id\n"),
        "enable_agent.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "DELETE FROM agents_disabled\nWHERE agent_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub agent_id: &'a str,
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
                    .bind(Clone::clone(&self.agent_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod get_agent_model_preferences {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_agent_model_preferences.sql"),
        "SELECT document\nFROM agent_model_preferences\nWHERE agent_id = :agent_id\n"),
        "get_agent_model_preferences.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT document\nFROM agent_model_preferences\nWHERE agent_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub agent_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub document: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { document: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.agent_id))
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
pub mod get_agent_operation {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_agent_operation.sql"),
        "SELECT action, payload, profile_id\nFROM agents_operations\nWHERE request_id = :request_id\n"),
        "get_agent_operation.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT action, payload, profile_id\nFROM agents_operations\nWHERE request_id = ?\n";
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
        pub action: String,
        pub payload: String,
        pub profile_id: Option<String>,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 2)?;
        Result::Ok(Row {
            action: __reylo_0,
            payload: __reylo_1,
            profile_id: __reylo_2,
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
pub mod get_agent_preferences {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_agent_preferences.sql"),
        "SELECT revision, default_selection\nFROM agents_preferences\nWHERE singleton = 1\n"),
        "get_agent_preferences.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT revision, default_selection\nFROM agents_preferences\nWHERE singleton = 1\n";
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
        pub revision: i64,
        pub default_selection: Option<String>,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<i64, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 1)?;
        Result::Ok(Row {
            revision: __reylo_0,
            default_selection: __reylo_1,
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
pub mod get_agent_profile {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_agent_profile.sql"),
        "SELECT profile_id, name, configuration\nFROM agents_profiles\nWHERE profile_id = :profile_id\n"),
        "get_agent_profile.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT profile_id, name, configuration\nFROM agents_profiles\nWHERE profile_id = ?\n";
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
        pub profile_id: String,
        pub name: String,
        pub configuration: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        Result::Ok(Row {
            profile_id: __reylo_0,
            name: __reylo_1,
            configuration: __reylo_2,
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
pub mod get_agent_profile_configuration {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_agent_profile_configuration.sql"),
        "SELECT configuration\nFROM agents_profiles\nWHERE profile_id = :profile_id\n"),
        "get_agent_profile_configuration.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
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
pub mod get_agent_role_preference {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_agent_role_preference.sql"),
        "SELECT selection_json\nFROM agent_role_preferences\nWHERE role = :role\n"),
        "get_agent_role_preference.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT selection_json\nFROM agent_role_preferences\nWHERE role = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub role: &'a str,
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
                        .bind(Clone::clone(&self.role))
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
pub mod increment_agent_selections {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/increment_agent_selections.sql"),
        "INSERT INTO agents_ranking (agent_id, explicit_selections)\nVALUES (:agent_id, 1)\nON CONFLICT(agent_id) DO UPDATE SET explicit_selections = min(explicit_selections + 1, 4294967295)\n"),
        "increment_agent_selections.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO agents_ranking (agent_id, explicit_selections)\nVALUES (?, 1)\nON CONFLICT(agent_id) DO UPDATE SET explicit_selections = min(explicit_selections + 1, 4294967295)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub agent_id: &'a str,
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
                    .bind(Clone::clone(&self.agent_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod insert_agent_operation {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/insert_agent_operation.sql"),
        "INSERT INTO agents_operations (request_id, action, payload, profile_id)\nVALUES (:request_id, :action, :payload, :profile_id)\n"),
        "insert_agent_operation.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO agents_operations (request_id, action, payload, profile_id)\nVALUES (?, ?, ?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub request_id: &'a str,
        pub action: &'a str,
        pub payload: &'a str,
        pub profile_id: Option<&'a str>,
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
                    .bind(Clone::clone(&self.action))
                    .bind(Clone::clone(&self.payload))
                    .bind(
                        match &self.profile_id {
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
pub mod insert_agent_profile {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/insert_agent_profile.sql"),
        "INSERT INTO agents_profiles (profile_id, name, configuration)\nVALUES (:profile_id, :name, :configuration)\n"),
        "insert_agent_profile.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO agents_profiles (profile_id, name, configuration)\nVALUES (?, ?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub profile_id: &'a str,
        pub name: &'a str,
        pub configuration: &'a str,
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
                    .bind(Clone::clone(&self.profile_id))
                    .bind(Clone::clone(&self.name))
                    .bind(Clone::clone(&self.configuration))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod list_agent_profiles {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/list_agent_profiles.sql"),
        "SELECT profile_id, name, configuration\nFROM agents_profiles\nORDER BY sequence\n"),
        "list_agent_profiles.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT profile_id, name, configuration\nFROM agents_profiles\nORDER BY sequence\n";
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
        pub profile_id: String,
        pub name: String,
        pub configuration: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        Result::Ok(Row {
            profile_id: __reylo_0,
            name: __reylo_1,
            configuration: __reylo_2,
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
pub mod list_agent_rankings {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/list_agent_rankings.sql"),
        "SELECT agent_id, pinned, explicit_selections\nFROM agents_ranking\nWHERE pinned = 1 OR explicit_selections > 0\nORDER BY pinned DESC, explicit_selections DESC, agent_id ASC\n"),
        "list_agent_rankings.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT agent_id, pinned, explicit_selections\nFROM agents_ranking\nWHERE pinned = 1 OR explicit_selections > 0\nORDER BY pinned DESC, explicit_selections DESC, agent_id ASC\n";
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
        pub agent_id: String,
        pub pinned: i64,
        pub explicit_selections: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<i64, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<i64, _>(row, 2)?;
        Result::Ok(Row {
            agent_id: __reylo_0,
            pinned: __reylo_1,
            explicit_selections: __reylo_2,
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
pub mod list_disabled_agents {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/list_disabled_agents.sql"),
        "SELECT agent_id\nFROM agents_disabled\nORDER BY agent_id\n"),
        "list_disabled_agents.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT agent_id\nFROM agents_disabled\nORDER BY agent_id\n";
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
        pub agent_id: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { agent_id: __reylo_0 })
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
pub mod pin_agent {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/pin_agent.sql"),
        "INSERT INTO agents_ranking (agent_id, pinned)\nVALUES (:agent_id, 1)\nON CONFLICT(agent_id) DO UPDATE SET pinned = 1\n"),
        "pin_agent.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO agents_ranking (agent_id, pinned)\nVALUES (?, 1)\nON CONFLICT(agent_id) DO UPDATE SET pinned = 1\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub agent_id: &'a str,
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
                    .bind(Clone::clone(&self.agent_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod save_agent_model_preferences {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/save_agent_model_preferences.sql"),
        "INSERT INTO agent_model_preferences (agent_id, document)\nVALUES (:agent_id, :document)\nON CONFLICT(agent_id) DO UPDATE SET document = excluded.document\n"),
        "save_agent_model_preferences.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO agent_model_preferences (agent_id, document)\nVALUES (?, ?)\nON CONFLICT(agent_id) DO UPDATE SET document = excluded.document\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub agent_id: &'a str,
        pub document: &'a str,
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
                    .bind(Clone::clone(&self.agent_id))
                    .bind(Clone::clone(&self.document))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod set_agent_default {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/set_agent_default.sql"),
        "UPDATE agents_preferences\nSET default_selection = :default_selection\nWHERE singleton = 1\n"),
        "set_agent_default.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE agents_preferences\nSET default_selection = ?\nWHERE singleton = 1\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub default_selection: Option<&'a str>,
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
                        match &self.default_selection {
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
pub mod set_agent_role_preference {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/set_agent_role_preference.sql"),
        "INSERT INTO agent_role_preferences (role, selection_json)\nVALUES (:role, :selection_json)\nON CONFLICT(role) DO UPDATE SET selection_json = excluded.selection_json\n"),
        "set_agent_role_preference.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO agent_role_preferences (role, selection_json)\nVALUES (?, ?)\nON CONFLICT(role) DO UPDATE SET selection_json = excluded.selection_json\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub role: &'a str,
        pub selection_json: &'a str,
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
                    .bind(Clone::clone(&self.role))
                    .bind(Clone::clone(&self.selection_json))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
