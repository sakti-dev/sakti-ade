// Written by `reylo generate:rust-sqlx` from src/toolkits/leader_queries: edit the queries and run it again, never this file.

pub mod block_stale_turns {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("leader_queries/block_stale_turns.sql"),
        "UPDATE toolkit_leader_turns SET state='blocked',error_code='stale_build'\nWHERE state='queued' AND NOT EXISTS(SELECT 1 FROM lifecycle_state s\n  WHERE s.build_id=toolkit_leader_turns.build_id AND s.phase='build'\n    AND s.round=toolkit_leader_turns.round AND s.review_id IS NULL)\n"),
        "block_stale_turns.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE toolkit_leader_turns SET state='blocked',error_code='stale_build'\nWHERE state='queued' AND NOT EXISTS(SELECT 1 FROM lifecycle_state s\n  WHERE s.build_id=toolkit_leader_turns.build_id AND s.phase='build'\n    AND s.round=toolkit_leader_turns.round AND s.review_id IS NULL)\n";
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
pub mod claim_worker_message {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("leader_queries/claim_worker_message.sql"),
        "UPDATE toolkit_leader_turns SET state='running' WHERE turn_id=:turn_id AND state='queued'\n"),
        "claim_worker_message.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE toolkit_leader_turns SET state='running' WHERE turn_id=? AND state='queued'\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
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
                    .bind(Clone::clone(&self.turn_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod next_leader_graph {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("leader_queries/next_leader_graph.sql"),
        "SELECT b.mission_id,g.operation_id,b.build_id FROM slice_generations g JOIN build_authorizations b USING(build_id)\nJOIN mission_approvals a USING(mission_id) JOIN mission_delivery_gate d USING(mission_id,build_id)\nLEFT JOIN lifecycle_state s USING(build_id) WHERE g.state='planning' AND b.state='ready'\nAND d.spec_revision=b.revision AND d.approved_revision=b.revision\nAND coalesce(s.phase,'build')='build' AND coalesce(s.resume_required,0)=0 AND s.review_id IS NULL AND s.blocker IS NULL\nAND NOT EXISTS(SELECT 1 FROM specify_turns t WHERE t.turn_id=g.operation_id OR (t.mission_id=b.mission_id AND t.state IN ('queued','running')))\nORDER BY a.sequence LIMIT 1\n"),
        "next_leader_graph.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT b.mission_id,g.operation_id,b.build_id FROM slice_generations g JOIN build_authorizations b USING(build_id)\nJOIN mission_approvals a USING(mission_id) JOIN mission_delivery_gate d USING(mission_id,build_id)\nLEFT JOIN lifecycle_state s USING(build_id) WHERE g.state='planning' AND b.state='ready'\nAND d.spec_revision=b.revision AND d.approved_revision=b.revision\nAND coalesce(s.phase,'build')='build' AND coalesce(s.resume_required,0)=0 AND s.review_id IS NULL AND s.blocker IS NULL\nAND NOT EXISTS(SELECT 1 FROM specify_turns t WHERE t.turn_id=g.operation_id OR (t.mission_id=b.mission_id AND t.state IN ('queued','running')))\nORDER BY a.sequence LIMIT 1\n";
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
        pub mission_id: String,
        pub operation_id: String,
        pub build_id: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        let __reylo_2 = reylo::sqlx::Row::try_get::<String, _>(row, 2)?;
        Result::Ok(Row {
            mission_id: __reylo_0,
            operation_id: __reylo_1,
            build_id: __reylo_2,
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
pub mod next_worker_message {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("leader_queries/next_worker_message.sql"),
        "SELECT t.turn_id,t.mission_id,a.selection_json,t.message,w.slice_id\nFROM toolkit_leader_turns t JOIN lifecycle_state s USING(build_id,round)\nJOIN build_authorizations b USING(build_id,mission_id)\nJOIN mission_delivery_gate g USING(mission_id,build_id)\nJOIN mission_approvals a USING(mission_id)\nJOIN lifecycle_worker_attempts w USING(build_id,attempt_id)\nJOIN worker_runs r ON r.operation_id=t.source_operation AND r.attempt_id=t.attempt_id\nWHERE t.state='queued' AND s.phase='build' AND s.resume_required=0 AND s.review_id IS NULL\n  AND b.state='ready' AND g.spec_revision=b.revision AND g.approved_revision=b.revision\nORDER BY t.seq LIMIT 1\n"),
        "next_worker_message.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT t.turn_id,t.mission_id,a.selection_json,t.message,w.slice_id\nFROM toolkit_leader_turns t JOIN lifecycle_state s USING(build_id,round)\nJOIN build_authorizations b USING(build_id,mission_id)\nJOIN mission_delivery_gate g USING(mission_id,build_id)\nJOIN mission_approvals a USING(mission_id)\nJOIN lifecycle_worker_attempts w USING(build_id,attempt_id)\nJOIN worker_runs r ON r.operation_id=t.source_operation AND r.attempt_id=t.attempt_id\nWHERE t.state='queued' AND s.phase='build' AND s.resume_required=0 AND s.review_id IS NULL\n  AND b.state='ready' AND g.spec_revision=b.revision AND g.approved_revision=b.revision\nORDER BY t.seq LIMIT 1\n";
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
        pub turn_id: String,
        pub mission_id: String,
        pub selection_json: String,
        pub message: String,
        pub slice_id: String,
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
        Result::Ok(Row {
            turn_id: __reylo_0,
            mission_id: __reylo_1,
            selection_json: __reylo_2,
            message: __reylo_3,
            slice_id: __reylo_4,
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
