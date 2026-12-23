// Written by `reylo generate:rust-sqlx` from src/projects/onboarding/outbox_queries: edit the queries and run it again, never this file.

pub mod acknowledge {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("outbox_queries/acknowledge.sql"),
        "UPDATE project_onboarding_notifications\nSET delivered_ms = max(created_ms, :delivered_ms::integer)\nWHERE notification_id = :notification_id AND delivered_ms IS NULL\n"),
        "acknowledge.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE project_onboarding_notifications\nSET delivered_ms = max(created_ms, CAST(? AS INTEGER))\nWHERE notification_id = ? AND delivered_ms IS NULL\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub delivered_ms: i64,
        pub notification_id: &'a str,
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
                    .bind(Clone::clone(&self.delivered_ms))
                    .bind(Clone::clone(&self.notification_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod insert {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("outbox_queries/insert.sql"),
        "INSERT INTO project_onboarding_notifications (\n    notification_id, project_id, project_name, root_path, branch, commit_oid,\n    summary, captain_handoff, changed_files_json, scripts_json, workflow_skills_json, created_ms\n) VALUES (\n    :notification_id, :project_id, :project_name, :root_path, :branch, :commit_oid,\n    :summary, :captain_handoff, :changed_files_json, :scripts_json, :workflow_skills_json, :created_ms\n)\n"),
        "insert.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO project_onboarding_notifications (\n    notification_id, project_id, project_name, root_path, branch, commit_oid,\n    summary, captain_handoff, changed_files_json, scripts_json, workflow_skills_json, created_ms\n) VALUES (\n    ?, ?, ?, ?, ?, ?,\n    ?, ?, ?, ?, ?, ?\n)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub notification_id: &'a str,
        pub project_id: &'a str,
        pub project_name: &'a str,
        pub root_path: &'a str,
        pub branch: &'a str,
        pub commit_oid: &'a str,
        pub summary: &'a str,
        pub captain_handoff: &'a str,
        pub changed_files_json: &'a str,
        pub scripts_json: &'a str,
        pub workflow_skills_json: &'a str,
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
                    .bind(Clone::clone(&self.notification_id))
                    .bind(Clone::clone(&self.project_id))
                    .bind(Clone::clone(&self.project_name))
                    .bind(Clone::clone(&self.root_path))
                    .bind(Clone::clone(&self.branch))
                    .bind(Clone::clone(&self.commit_oid))
                    .bind(Clone::clone(&self.summary))
                    .bind(Clone::clone(&self.captain_handoff))
                    .bind(Clone::clone(&self.changed_files_json))
                    .bind(Clone::clone(&self.scripts_json))
                    .bind(Clone::clone(&self.workflow_skills_json))
                    .bind(Clone::clone(&self.created_ms))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod pending {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("outbox_queries/pending.sql"),
        "SELECT notification_id, project_id, project_name, root_path, branch, commit_oid,\n       summary, captain_handoff, changed_files_json, scripts_json, workflow_skills_json, created_ms\nFROM project_onboarding_notifications\nWHERE delivered_ms IS NULL\nORDER BY created_ms, notification_id\n"),
        "pending.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT notification_id, project_id, project_name, root_path, branch, commit_oid,\n       summary, captain_handoff, changed_files_json, scripts_json, workflow_skills_json, created_ms\nFROM project_onboarding_notifications\nWHERE delivered_ms IS NULL\nORDER BY created_ms, notification_id\n";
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
        pub notification_id: String,
        pub project_id: String,
        pub project_name: String,
        pub root_path: String,
        pub branch: String,
        pub commit_oid: String,
        pub summary: String,
        pub captain_handoff: String,
        pub changed_files_json: String,
        pub scripts_json: String,
        pub workflow_skills_json: String,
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
        let __reylo_8 = reylo::sqlx::Row::try_get::<String, _>(row, 8)?;
        let __reylo_9 = reylo::sqlx::Row::try_get::<String, _>(row, 9)?;
        let __reylo_10 = reylo::sqlx::Row::try_get::<String, _>(row, 10)?;
        let __reylo_11 = reylo::sqlx::Row::try_get::<i64, _>(row, 11)?;
        Result::Ok(Row {
            notification_id: __reylo_0,
            project_id: __reylo_1,
            project_name: __reylo_2,
            root_path: __reylo_3,
            branch: __reylo_4,
            commit_oid: __reylo_5,
            summary: __reylo_6,
            captain_handoff: __reylo_7,
            changed_files_json: __reylo_8,
            scripts_json: __reylo_9,
            workflow_skills_json: __reylo_10,
            created_ms: __reylo_11,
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
