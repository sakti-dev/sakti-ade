// Written by `reylo generate:rust-sqlx` from src/missions/diffs/queries: edit the queries and run it again, never this file.

pub mod get_build {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_build.sql"),
        "SELECT g.build_id FROM mission_approvals a\n LEFT JOIN mission_delivery_gate g USING(mission_id)\nWHERE a.mission_id=:mission_id\n"),
        "get_build.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT g.build_id FROM mission_approvals a\n LEFT JOIN mission_delivery_gate g USING(mission_id)\nWHERE a.mission_id=?\n";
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
        pub build_id: Option<String>,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 0)?;
        Result::Ok(Row { build_id: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.mission_id))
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
pub mod get_onboarding_draft {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_onboarding_draft.sql"),
        "SELECT m.project_id, p.common_dir,\n      CAST(json_extract(o.document,'$.state') AS TEXT) AS state,\n      CAST(json_extract(o.document,'$.base_commit') AS TEXT) AS base_commit,\n      CAST(json_extract(o.document,'$.worktree_path') AS TEXT) AS path,\n      CAST(json_extract(o.document,'$.worktree_identity[0]') AS INTEGER) AS device,\n      CAST(json_extract(o.document,'$.worktree_identity[1]') AS INTEGER) AS inode\n FROM onboarding_missions m\n LEFT JOIN projects p USING(project_id)\n LEFT JOIN project_onboarding o USING(project_id)\nWHERE m.mission_id=:mission_id\n"),
        "get_onboarding_draft.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT m.project_id, p.common_dir,\n      CAST(json_extract(o.document,'$.state') AS TEXT) AS state,\n      CAST(json_extract(o.document,'$.base_commit') AS TEXT) AS base_commit,\n      CAST(json_extract(o.document,'$.worktree_path') AS TEXT) AS path,\n      CAST(json_extract(o.document,'$.worktree_identity[0]') AS INTEGER) AS device,\n      CAST(json_extract(o.document,'$.worktree_identity[1]') AS INTEGER) AS inode\n FROM onboarding_missions m\n LEFT JOIN projects p USING(project_id)\n LEFT JOIN project_onboarding o USING(project_id)\nWHERE m.mission_id=?\n";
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
        pub project_id: String,
        pub common_dir: Option<String>,
        pub state: Option<String>,
        pub base_commit: Option<String>,
        pub path: Option<String>,
        pub device: Option<i64>,
        pub inode: Option<i64>,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 2)?;
        let __reylo_3 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 3)?;
        let __reylo_4 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 4)?;
        let __reylo_5 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 6)?;
        Result::Ok(Row {
            project_id: __reylo_0,
            common_dir: __reylo_1,
            state: __reylo_2,
            base_commit: __reylo_3,
            path: __reylo_4,
            device: __reylo_5,
            inode: __reylo_6,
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
                        .bind(Clone::clone(&self.mission_id))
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
pub mod get_onboarding_project {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_onboarding_project.sql"),
        "SELECT m.project_id, p.name FROM onboarding_missions m\nJOIN projects p USING(project_id) WHERE m.mission_id=:mission_id\n"),
        "get_onboarding_project.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT m.project_id, p.name FROM onboarding_missions m\nJOIN projects p USING(project_id) WHERE m.mission_id=?\n";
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
        pub project_id: String,
        pub name: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        Result::Ok(Row {
            project_id: __reylo_0,
            name: __reylo_1,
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
                        .bind(Clone::clone(&self.mission_id))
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
pub mod get_review {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_review.sql"),
        "SELECT r.input_json FROM lifecycle_state s\n JOIN lifecycle_reviews r USING(build_id,review_id)\nWHERE s.build_id=:build_id AND s.review_id=:review_id AND s.phase='in_review'\n"),
        "get_review.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT r.input_json FROM lifecycle_state s\n JOIN lifecycle_reviews r USING(build_id,review_id)\nWHERE s.build_id=? AND s.review_id=? AND s.phase='in_review'\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub build_id: &'a str,
        pub review_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub input_json: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { input_json: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.build_id))
                        .bind(Clone::clone(&self.review_id))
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
pub mod get_worker {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_worker.sql"),
        "SELECT project_id,slice_id,base_commit,branch,directory_id,path\n  FROM lifecycle_worker_attempts WHERE build_id=:build_id AND attempt_id=:attempt_id\n UNION ALL\nSELECT project_id,slice_id,base_commit,branch,directory_id,path\n  FROM slice_attempts WHERE build_id=:build_id AND attempt_id=:attempt_id AND state='prepared'\n LIMIT 1\n"),
        "get_worker.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT project_id,slice_id,base_commit,branch,directory_id,path\n  FROM lifecycle_worker_attempts WHERE build_id=? AND attempt_id=?\n UNION ALL\nSELECT project_id,slice_id,base_commit,branch,directory_id,path\n  FROM slice_attempts WHERE build_id=? AND attempt_id=? AND state='prepared'\n LIMIT 1\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub build_id: &'a str,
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
        pub slice_id: String,
        pub base_commit: String,
        pub branch: String,
        pub directory_id: Option<String>,
        pub path: String,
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
        let __reylo_5 = reylo::sqlx::Row::try_get::<String, _>(row, 5)?;
        Result::Ok(Row {
            project_id: __reylo_0,
            slice_id: __reylo_1,
            base_commit: __reylo_2,
            branch: __reylo_3,
            directory_id: __reylo_4,
            path: __reylo_5,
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
                        .bind(Clone::clone(&self.build_id))
                        .bind(Clone::clone(&self.attempt_id))
                        .bind(Clone::clone(&self.build_id))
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
pub mod insert_incident {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/insert_incident.sql"),
        "INSERT INTO mission_diff_incidents\n(incident_id,mission_id,project_id,build_id,reason) VALUES(:incident_id, :mission_id, :project_id, :build_id, :reason)\n"),
        "insert_incident.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO mission_diff_incidents\n(incident_id,mission_id,project_id,build_id,reason) VALUES(?, ?, ?, ?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub incident_id: &'a str,
        pub mission_id: &'a str,
        pub project_id: &'a str,
        pub build_id: &'a str,
        pub reason: &'a str,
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
                    .bind(Clone::clone(&self.incident_id))
                    .bind(Clone::clone(&self.mission_id))
                    .bind(Clone::clone(&self.project_id))
                    .bind(Clone::clone(&self.build_id))
                    .bind(Clone::clone(&self.reason))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod list_pending {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/list_pending.sql"),
        "SELECT i.incident_id,i.mission_id,i.project_id\n FROM mission_diff_pending_wakes w\n JOIN mission_diff_incidents i USING(incident_id)\nORDER BY w.sequence LIMIT 100\n"),
        "list_pending.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT i.incident_id,i.mission_id,i.project_id\n FROM mission_diff_pending_wakes w\n JOIN mission_diff_incidents i USING(incident_id)\nORDER BY w.sequence LIMIT 100\n";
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
        pub incident_id: String,
        pub mission_id: String,
        pub project_id: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        Result::Ok(Row {
            incident_id: __reylo_0,
            mission_id: __reylo_1,
            project_id: __reylo_2,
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
        "SELECT p.project_id, CAST(coalesce(json_extract(p.project_json,'$.name'),p.project_id) AS TEXT) AS name,\n      m.state, m.base_commit, m.branch, m.directory_id, m.path, m.location\n FROM mission_members p\n  LEFT JOIN build_members m ON m.build_id=:build_id::nullable(text) AND m.project_id=p.project_id\nWHERE p.mission_id=:mission_id ORDER BY p.ordinal\n"),
        "list_projects.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT p.project_id, CAST(coalesce(json_extract(p.project_json,'$.name'),p.project_id) AS TEXT) AS name,\n      m.state, m.base_commit, m.branch, m.directory_id, m.path, m.location\n FROM mission_members p\n  LEFT JOIN build_members m ON m.build_id=CAST(? AS TEXT) AND m.project_id=p.project_id\nWHERE p.mission_id=? ORDER BY p.ordinal\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub build_id: Option<&'a str>,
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
        pub project_id: String,
        pub name: String,
        pub state: Option<String>,
        pub base_commit: Option<String>,
        pub branch: Option<String>,
        pub directory_id: Option<String>,
        pub path: Option<String>,
        pub location: Option<String>,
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
        Result::Ok(Row {
            project_id: __reylo_0,
            name: __reylo_1,
            state: __reylo_2,
            base_commit: __reylo_3,
            branch: __reylo_4,
            directory_id: __reylo_5,
            path: __reylo_6,
            location: __reylo_7,
        })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Vec<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                .bind(
                    match &self.build_id {
                        Option::Some(v) => Option::Some(Clone::clone(v)),
                        Option::None => Option::None,
                    },
                )
                .bind(Clone::clone(&self.mission_id))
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
                    .bind(
                        match &self.build_id {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.mission_id))
                    .fetch(db),
                __reylo_decode,
            )
        }
    }
}
pub mod list_workers {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/list_workers.sql"),
        "WITH candidates AS (\n    SELECT w.attempt_id,w.project_id,w.slice_id,w.base_commit,w.branch,w.directory_id,w.path\n      FROM lifecycle_current_workers c\n      JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)\n     WHERE c.build_id=:build_id\n    UNION ALL\n    SELECT a.attempt_id,a.project_id,a.slice_id,a.base_commit,a.branch,a.directory_id,a.path\n      FROM slice_attempts a\n     WHERE a.build_id=:build_id AND a.state='prepared'\n       AND NOT EXISTS (SELECT 1 FROM lifecycle_current_workers c\n                        WHERE c.build_id=a.build_id AND c.slice_id=a.slice_id)\n), declarations AS (\n    SELECT entry.value FROM slice_generations g, json_each(g.graph,'$.slices') entry\n     WHERE g.build_id=:build_id\n    UNION ALL\n    SELECT entry.value FROM lifecycle_rework r, json_each(r.graph_json) entry\n     WHERE r.build_id=:build_id\n    UNION ALL\n    SELECT entry.value FROM toolkit_slice_changes t, json_each(t.replacements) entry\n     WHERE t.build_id=:build_id AND t.action='split'\n)\nSELECT c.attempt_id,c.project_id,\n       CAST(coalesce((SELECT json_extract(value,'$.title') FROM declarations\n                  WHERE json_extract(value,'$.id')=c.slice_id LIMIT 1),c.slice_id) AS TEXT) AS title,\n       c.base_commit,c.branch,c.directory_id,c.path\n  FROM candidates c\n WHERE NOT EXISTS (SELECT 1 FROM lifecycle_integrations i\n                    WHERE i.build_id=:build_id AND i.attempt_id=c.attempt_id)\n ORDER BY c.project_id,c.slice_id,c.attempt_id LIMIT :limit\n"),
        "list_workers.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "WITH candidates AS (\n    SELECT w.attempt_id,w.project_id,w.slice_id,w.base_commit,w.branch,w.directory_id,w.path\n      FROM lifecycle_current_workers c\n      JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)\n     WHERE c.build_id=?\n    UNION ALL\n    SELECT a.attempt_id,a.project_id,a.slice_id,a.base_commit,a.branch,a.directory_id,a.path\n      FROM slice_attempts a\n     WHERE a.build_id=? AND a.state='prepared'\n       AND NOT EXISTS (SELECT 1 FROM lifecycle_current_workers c\n                        WHERE c.build_id=a.build_id AND c.slice_id=a.slice_id)\n), declarations AS (\n    SELECT entry.value FROM slice_generations g, json_each(g.graph,'$.slices') entry\n     WHERE g.build_id=?\n    UNION ALL\n    SELECT entry.value FROM lifecycle_rework r, json_each(r.graph_json) entry\n     WHERE r.build_id=?\n    UNION ALL\n    SELECT entry.value FROM toolkit_slice_changes t, json_each(t.replacements) entry\n     WHERE t.build_id=? AND t.action='split'\n)\nSELECT c.attempt_id,c.project_id,\n       CAST(coalesce((SELECT json_extract(value,'$.title') FROM declarations\n                  WHERE json_extract(value,'$.id')=c.slice_id LIMIT 1),c.slice_id) AS TEXT) AS title,\n       c.base_commit,c.branch,c.directory_id,c.path\n  FROM candidates c\n WHERE NOT EXISTS (SELECT 1 FROM lifecycle_integrations i\n                    WHERE i.build_id=? AND i.attempt_id=c.attempt_id)\n ORDER BY c.project_id,c.slice_id,c.attempt_id LIMIT ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub build_id: &'a str,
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
        pub attempt_id: String,
        pub project_id: String,
        pub title: String,
        pub base_commit: String,
        pub branch: String,
        pub directory_id: Option<String>,
        pub path: String,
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
        let __reylo_5 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<String, _>(row, 6)?;
        Result::Ok(Row {
            attempt_id: __reylo_0,
            project_id: __reylo_1,
            title: __reylo_2,
            base_commit: __reylo_3,
            branch: __reylo_4,
            directory_id: __reylo_5,
            path: __reylo_6,
        })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Vec<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                .bind(Clone::clone(&self.build_id))
                .bind(Clone::clone(&self.build_id))
                .bind(Clone::clone(&self.build_id))
                .bind(Clone::clone(&self.build_id))
                .bind(Clone::clone(&self.build_id))
                .bind(Clone::clone(&self.build_id))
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
                    .bind(Clone::clone(&self.build_id))
                    .bind(Clone::clone(&self.build_id))
                    .bind(Clone::clone(&self.build_id))
                    .bind(Clone::clone(&self.build_id))
                    .bind(Clone::clone(&self.build_id))
                    .bind(Clone::clone(&self.build_id))
                    .bind(Clone::clone(&self.limit))
                    .fetch(db),
                __reylo_decode,
            )
        }
    }
}
pub mod observe_member {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/observe_member.sql"),
        "SELECT b.build_id,b.revision,b.state AS build_state,m.project_id,\n      m.state AS member_state,m.base_branch,m.base_commit,m.branch,\n      m.location,m.directory_id,m.path,i.sequence,i.active\n FROM mission_approvals a\n LEFT JOIN mission_delivery_gate g ON g.mission_id=a.mission_id\n LEFT JOIN build_authorizations b\n   ON b.mission_id=a.mission_id AND b.build_id=g.build_id\n LEFT JOIN build_members m ON m.build_id=b.build_id AND m.project_id=:project_id\n LEFT JOIN mission_diff_incidents i ON i.sequence=(\n     SELECT sequence FROM mission_diff_incidents\n      WHERE mission_id=:mission_id AND project_id=:project_id ORDER BY sequence DESC LIMIT 1\n )\nWHERE a.mission_id=:mission_id\n"),
        "observe_member.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT b.build_id,b.revision,b.state AS build_state,m.project_id,\n      m.state AS member_state,m.base_branch,m.base_commit,m.branch,\n      m.location,m.directory_id,m.path,i.sequence,i.active\n FROM mission_approvals a\n LEFT JOIN mission_delivery_gate g ON g.mission_id=a.mission_id\n LEFT JOIN build_authorizations b\n   ON b.mission_id=a.mission_id AND b.build_id=g.build_id\n LEFT JOIN build_members m ON m.build_id=b.build_id AND m.project_id=?\n LEFT JOIN mission_diff_incidents i ON i.sequence=(\n     SELECT sequence FROM mission_diff_incidents\n      WHERE mission_id=? AND project_id=? ORDER BY sequence DESC LIMIT 1\n )\nWHERE a.mission_id=?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub project_id: &'a str,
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
        pub build_id: Option<String>,
        pub revision: Option<i64>,
        pub build_state: Option<String>,
        pub project_id: Option<String>,
        pub member_state: Option<String>,
        pub base_branch: Option<String>,
        pub base_commit: Option<String>,
        pub branch: Option<String>,
        pub location: Option<String>,
        pub directory_id: Option<String>,
        pub path: Option<String>,
        pub sequence: Option<i64>,
        pub active: Option<i64>,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 2)?;
        let __reylo_3 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 3)?;
        let __reylo_4 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 4)?;
        let __reylo_5 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 6)?;
        let __reylo_7 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 7)?;
        let __reylo_8 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 8)?;
        let __reylo_9 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 9)?;
        let __reylo_10 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 10)?;
        let __reylo_11 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 11)?;
        let __reylo_12 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 12)?;
        Result::Ok(Row {
            build_id: __reylo_0,
            revision: __reylo_1,
            build_state: __reylo_2,
            project_id: __reylo_3,
            member_state: __reylo_4,
            base_branch: __reylo_5,
            base_commit: __reylo_6,
            branch: __reylo_7,
            location: __reylo_8,
            directory_id: __reylo_9,
            path: __reylo_10,
            sequence: __reylo_11,
            active: __reylo_12,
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
                        .bind(Clone::clone(&self.mission_id))
                        .bind(Clone::clone(&self.project_id))
                        .bind(Clone::clone(&self.mission_id))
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
pub mod queue_incident {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/queue_incident.sql"),
        "INSERT INTO mission_diff_pending_wakes(incident_id) VALUES(:incident_id)\n"),
        "queue_incident.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO mission_diff_pending_wakes(incident_id) VALUES(?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub incident_id: &'a str,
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
                    .bind(Clone::clone(&self.incident_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod resolve_incident {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/resolve_incident.sql"),
        "UPDATE mission_diff_incidents SET active=0 WHERE sequence=:sequence AND active=1\n"),
        "resolve_incident.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE mission_diff_incidents SET active=0 WHERE sequence=? AND active=1\n";
    #[derive(Debug, Clone)]
    pub struct Params {
        pub sequence: i64,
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
                    .bind(Clone::clone(&self.sequence))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
