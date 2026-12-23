// Written by `reylo generate:rust-sqlx` from src/toolkits/scripts/queries: edit the queries and run it again, never this file.

pub mod get_worker_project {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_worker_project.sql"),
        "SELECT project_id FROM lifecycle_worker_attempts WHERE attempt_id = :attempt_id\n"),
        "get_worker_project.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT project_id FROM lifecycle_worker_attempts WHERE attempt_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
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
        pub project_id: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { project_id: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.attempt_id))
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
pub mod list_mission_projects {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/list_mission_projects.sql"),
        "SELECT p.project_id, CAST(COALESCE(json_extract(p.project_json, '$.name'), p.project_id) AS TEXT) AS name,\n       m.state, m.base_commit, m.branch, m.location, m.directory_id, m.path, m.error\nFROM mission_members p\nLEFT JOIN mission_delivery_gate g USING(mission_id)\nLEFT JOIN build_members m ON m.build_id = g.build_id AND m.project_id = p.project_id\nWHERE p.mission_id = :mission_id\n  AND (:project_id::nullable(text) IS NULL OR p.project_id = :project_id::nullable(text))\nORDER BY p.ordinal\n"),
        "list_mission_projects.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT p.project_id, CAST(COALESCE(json_extract(p.project_json, '$.name'), p.project_id) AS TEXT) AS name,\n       m.state, m.base_commit, m.branch, m.location, m.directory_id, m.path, m.error\nFROM mission_members p\nLEFT JOIN mission_delivery_gate g USING(mission_id)\nLEFT JOIN build_members m ON m.build_id = g.build_id AND m.project_id = p.project_id\nWHERE p.mission_id = ?\n  AND (CAST(? AS TEXT) IS NULL OR p.project_id = CAST(? AS TEXT))\nORDER BY p.ordinal\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub mission_id: &'a str,
        pub project_id: Option<&'a str>,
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
        pub state: Option<String>,
        pub base_commit: Option<String>,
        pub branch: Option<String>,
        pub location: Option<String>,
        pub directory_id: Option<String>,
        pub path: Option<String>,
        pub error: Option<String>,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 2)?;
        let __reylo_3 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 3)?;
        let __reylo_4 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 4)?;
        let __reylo_5 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 6)?;
        let __reylo_7 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 7)?;
        let __reylo_8 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 8)?;
        Result::Ok(Row {
            project_id: __reylo_0,
            name: __reylo_1,
            state: __reylo_2,
            base_commit: __reylo_3,
            branch: __reylo_4,
            location: __reylo_5,
            directory_id: __reylo_6,
            path: __reylo_7,
            error: __reylo_8,
        })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Vec<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                .bind(Clone::clone(&self.mission_id))
                .bind(
                    match &self.project_id {
                        Option::Some(v) => Option::Some(Clone::clone(v)),
                        Option::None => Option::None,
                    },
                )
                .bind(
                    match &self.project_id {
                        Option::Some(v) => Option::Some(Clone::clone(v)),
                        Option::None => Option::None,
                    },
                )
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
                    .bind(Clone::clone(&self.mission_id))
                    .bind(
                        match &self.project_id {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(
                        match &self.project_id {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .fetch(db),
                __reylo_decode,
            )
        }
    }
}
pub mod mission_exists {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/mission_exists.sql"),
        "SELECT EXISTS(SELECT 1 FROM mission_approvals WHERE mission_id = :mission_id) AS present\n"),
        "mission_exists.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT EXISTS(SELECT 1 FROM mission_approvals WHERE mission_id = ?) AS present\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub mission_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub present: bool,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<bool, _>(row, 0)?;
        Result::Ok(Row { present: __reylo_0 })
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
                            .bind(Clone::clone(&self.mission_id))
                            .fetch(db),
                        SQL,
                    )
                    .await?,
            )
        }
    }
}
