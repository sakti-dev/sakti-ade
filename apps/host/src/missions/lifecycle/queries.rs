// Written by `reylo generate:rust-sqlx` from src/missions/lifecycle/queries: edit the queries and run it again, never this file.

pub mod complete_resume {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/complete_resume.sql"),
        "UPDATE mission_resumes SET completed = 1\nWHERE mission_id = :mission_id AND request_id = :request_id\n"),
        "complete_resume.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE mission_resumes SET completed = 1\nWHERE mission_id = ? AND request_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub mission_id: &'a str,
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
                    .bind(Clone::clone(&self.mission_id))
                    .bind(Clone::clone(&self.request_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod get_lifecycle {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_lifecycle.sql"),
        "SELECT b.build_id, b.revision, COALESCE(s.phase, 'build') AS phase,\n       COALESCE(s.round, 1) AS round, COALESCE(s.version, 1) AS version,\n       s.review_id, s.blocker, COALESCE(s.resume_required, 0) AS resume_required\nFROM mission_approvals a\nLEFT JOIN mission_delivery_gate g USING(mission_id)\nLEFT JOIN build_authorizations b USING(mission_id, build_id)\nLEFT JOIN lifecycle_state s ON s.build_id = b.build_id\nWHERE a.mission_id = :mission_id\n"),
        "get_lifecycle.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT b.build_id, b.revision, COALESCE(s.phase, 'build') AS phase,\n       COALESCE(s.round, 1) AS round, COALESCE(s.version, 1) AS version,\n       s.review_id, s.blocker, COALESCE(s.resume_required, 0) AS resume_required\nFROM mission_approvals a\nLEFT JOIN mission_delivery_gate g USING(mission_id)\nLEFT JOIN build_authorizations b USING(mission_id, build_id)\nLEFT JOIN lifecycle_state s ON s.build_id = b.build_id\nWHERE a.mission_id = ?\n";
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
        pub revision: Option<i64>,
        pub phase: String,
        pub round: i64,
        pub version: i64,
        pub review_id: Option<String>,
        pub blocker: Option<String>,
        pub resume_required: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<Option<i64>, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        let __reylo_3 = reylo::sqlx::Row::try_get::<i64, _>(row, 3)?;
        let __reylo_4 = reylo::sqlx::Row::try_get::<i64, _>(row, 4)?;
        let __reylo_5 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 5)?;
        let __reylo_6 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 6)?;
        let __reylo_7 = reylo::sqlx::Row::try_get::<i64, _>(row, 7)?;
        Result::Ok(Row {
            build_id: __reylo_0,
            revision: __reylo_1,
            phase: __reylo_2,
            round: __reylo_3,
            version: __reylo_4,
            review_id: __reylo_5,
            blocker: __reylo_6,
            resume_required: __reylo_7,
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
pub mod get_resume {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/get_resume.sql"),
        "SELECT build_id, completed\nFROM mission_resumes\nWHERE mission_id = :mission_id AND request_id = :request_id\n"),
        "get_resume.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT build_id, completed\nFROM mission_resumes\nWHERE mission_id = ? AND request_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub mission_id: &'a str,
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
        pub build_id: String,
        pub completed: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<i64, _>(row, 1)?;
        Result::Ok(Row {
            build_id: __reylo_0,
            completed: __reylo_1,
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
pub mod is_build_ready {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/is_build_ready.sql"),
        "SELECT EXISTS(\n    SELECT 1 FROM build_authorizations WHERE build_id = :build_id AND state = 'ready'\n) AS ready\n"),
        "is_build_ready.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT EXISTS(\n    SELECT 1 FROM build_authorizations WHERE build_id = ? AND state = 'ready'\n) AS ready\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub build_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub ready: bool,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<bool, _>(row, 0)?;
        Result::Ok(Row { ready: __reylo_0 })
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
                            .bind(Clone::clone(&self.build_id))
                            .fetch(db),
                        SQL,
                    )
                    .await?,
            )
        }
    }
}
pub mod rebind_parked_adjustment {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/rebind_parked_adjustment.sql"),
        "UPDATE leader_adjustments AS j SET expected_version = :resumed_version\nWHERE j.build_id = :build_id AND j.state = 'holding' AND j.expected_version = :previous_version\n  AND EXISTS(\n      SELECT 1 FROM leader_adjustment_messages h\n      JOIN lifecycle_state s USING(build_id)\n      JOIN build_authorizations b USING(build_id, mission_id)\n      JOIN mission_delivery_gate g USING(build_id, mission_id)\n      WHERE h.turn_id = j.turn_id AND h.build_id = j.build_id\n        AND s.version = :resumed_version AND s.resume_required = 0 AND s.blocker IS NULL\n        AND s.phase = h.phase AND s.round = h.round AND s.review_id IS h.review_id\n        AND b.state = 'ready' AND b.revision = h.revision\n        AND g.spec_revision = h.revision AND g.approved_revision = h.revision\n  )\n"),
        "rebind_parked_adjustment.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE leader_adjustments AS j SET expected_version = ?\nWHERE j.build_id = ? AND j.state = 'holding' AND j.expected_version = ?\n  AND EXISTS(\n      SELECT 1 FROM leader_adjustment_messages h\n      JOIN lifecycle_state s USING(build_id)\n      JOIN build_authorizations b USING(build_id, mission_id)\n      JOIN mission_delivery_gate g USING(build_id, mission_id)\n      WHERE h.turn_id = j.turn_id AND h.build_id = j.build_id\n        AND s.version = ? AND s.resume_required = 0 AND s.blocker IS NULL\n        AND s.phase = h.phase AND s.round = h.round AND s.review_id IS h.review_id\n        AND b.state = 'ready' AND b.revision = h.revision\n        AND g.spec_revision = h.revision AND g.approved_revision = h.revision\n  )\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub resumed_version: i64,
        pub build_id: &'a str,
        pub previous_version: i64,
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
                    .bind(Clone::clone(&self.resumed_version))
                    .bind(Clone::clone(&self.build_id))
                    .bind(Clone::clone(&self.previous_version))
                    .bind(Clone::clone(&self.resumed_version))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod reserve_resume {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/reserve_resume.sql"),
        "INSERT OR IGNORE INTO mission_resumes(mission_id, request_id, build_id)\nVALUES (:mission_id, :request_id, :build_id)\n"),
        "reserve_resume.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT OR IGNORE INTO mission_resumes(mission_id, request_id, build_id)\nVALUES (?, ?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub mission_id: &'a str,
        pub request_id: &'a str,
        pub build_id: &'a str,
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
                    .bind(Clone::clone(&self.request_id))
                    .bind(Clone::clone(&self.build_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod unpark_lifecycle {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("queries/unpark_lifecycle.sql"),
        "UPDATE lifecycle_state SET resume_required = 0, version = version + 1\nWHERE build_id = :build_id AND version = :version AND phase IN ('build', 'verify')\n  AND round = :round AND resume_required = 1\n"),
        "unpark_lifecycle.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE lifecycle_state SET resume_required = 0, version = version + 1\nWHERE build_id = ? AND version = ? AND phase IN ('build', 'verify')\n  AND round = ? AND resume_required = 1\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub build_id: &'a str,
        pub version: i64,
        pub round: i64,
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
                    .bind(Clone::clone(&self.build_id))
                    .bind(Clone::clone(&self.version))
                    .bind(Clone::clone(&self.round))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
