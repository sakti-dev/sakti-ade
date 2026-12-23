// Written by `reylo generate:rust-sqlx` from src/services/queries: edit the queries and run it again, never this file.

pub mod claim_mission_preparation {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/claim_mission_preparation.sql"),
        "INSERT OR IGNORE INTO mission_preparations(request_id, state)\nVALUES (:request_id, 'running')\n"),
        "claim_mission_preparation.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT OR IGNORE INTO mission_preparations(request_id, state)\nVALUES (?, 'running')\n";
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
pub mod find_project_checkout {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/find_project_checkout.sql"),
        "SELECT root_path, common_dir FROM projects WHERE project_id = :project_id\n"),
        "find_project_checkout.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT root_path, common_dir FROM projects WHERE project_id = ?\n";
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
pub mod finish_mission_preparation {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/finish_mission_preparation.sql"),
        "UPDATE mission_preparations\nSET state = :state\nWHERE request_id = :request_id\n"),
        "finish_mission_preparation.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE mission_preparations\nSET state = ?\nWHERE request_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub state: &'a str,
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
                    .bind(Clone::clone(&self.state))
                    .bind(Clone::clone(&self.request_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
