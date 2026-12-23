// Written by `reylo generate:rust-sqlx` from src/conversations/context/context_queries: edit the queries and run it again, never this file.

pub mod close_raw_operation {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/close_raw_operation.sql"),
        "UPDATE context_raw_operations SET closed = 1 WHERE operation_id = :operation_id\n"),
        "close_raw_operation.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE context_raw_operations SET closed = 1 WHERE operation_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub operation_id: &'a str,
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
                    .bind(Clone::clone(&self.operation_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod context_tools {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/context_tools.sql"),
        "SELECT t.ordinal, CAST(json_object(\n    'id', t.ordinal, 'name', t.tool, 'started_ms', t.started_ms,\n    'ended_ms', t.ended_ms, 'status', t.status,\n    'arguments', json(t.arguments), 'result', json(t.result)\n) AS TEXT) AS tool\nFROM conversation_context_inputs i\nJOIN conversation_context_tools t ON t.input_ordinal = i.ordinal\nWHERE i.operation_id = :operation_id AND t.ordinal > :after\nORDER BY t.ordinal\nLIMIT :limit::integer\n"),
        "context_tools.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT t.ordinal, CAST(json_object(\n    'id', t.ordinal, 'name', t.tool, 'started_ms', t.started_ms,\n    'ended_ms', t.ended_ms, 'status', t.status,\n    'arguments', json(t.arguments), 'result', json(t.result)\n) AS TEXT) AS tool\nFROM conversation_context_inputs i\nJOIN conversation_context_tools t ON t.input_ordinal = i.ordinal\nWHERE i.operation_id = ? AND t.ordinal > ?\nORDER BY t.ordinal\nLIMIT CAST(? AS INTEGER)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub operation_id: &'a str,
        pub after: i64,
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
        pub tool: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<i64, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        Result::Ok(Row {
            ordinal: __reylo_0,
            tool: __reylo_1,
        })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Vec<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                .bind(Clone::clone(&self.operation_id))
                .bind(Clone::clone(&self.after))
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
                    .bind(Clone::clone(&self.operation_id))
                    .bind(Clone::clone(&self.after))
                    .bind(Clone::clone(&self.limit))
                    .fetch(db),
                __reylo_decode,
            )
        }
    }
}
pub mod finish_tool {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/finish_tool.sql"),
        "UPDATE conversation_context_tools\nSET ended_ms = :ended_ms, result = :result::nullable(text), status = :status\nWHERE ordinal = :ordinal AND status = 'running'\n"),
        "finish_tool.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE conversation_context_tools\nSET ended_ms = ?, result = CAST(? AS TEXT), status = ?\nWHERE ordinal = ? AND status = 'running'\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub ended_ms: Option<i64>,
        pub result: Option<&'a str>,
        pub status: &'a str,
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
                        match &self.ended_ms {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(
                        match &self.result {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.status))
                    .bind(Clone::clone(&self.ordinal))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod insert_delivery {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/insert_delivery.sql"),
        "INSERT INTO conversation_context_delivery\n    (input_ordinal, instruction_delivery, instruction_refresh_reason, session_transition)\nVALUES (:input_ordinal, :instruction_delivery, :instruction_refresh_reason::nullable(text), :session_transition)\n"),
        "insert_delivery.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO conversation_context_delivery\n    (input_ordinal, instruction_delivery, instruction_refresh_reason, session_transition)\nVALUES (?, ?, CAST(? AS TEXT), ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub input_ordinal: i64,
        pub instruction_delivery: &'a str,
        pub instruction_refresh_reason: Option<&'a str>,
        pub session_transition: &'a str,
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
                    .bind(Clone::clone(&self.input_ordinal))
                    .bind(Clone::clone(&self.instruction_delivery))
                    .bind(
                        match &self.instruction_refresh_reason {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.session_transition))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod insert_input {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/insert_input.sql"),
        "INSERT INTO conversation_context_inputs\n    (operation_id, purpose, captured_ms, selection, effective_model, instructions, input)\nVALUES (\n    :operation_id, :purpose, :captured_ms, :selection,\n    :effective_model::nullable(text), :instructions::nullable(text), :input::nullable(text)\n)\nRETURNING ordinal\n"),
        "insert_input.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO conversation_context_inputs\n    (operation_id, purpose, captured_ms, selection, effective_model, instructions, input)\nVALUES (\n    ?, ?, ?, ?,\n    CAST(? AS TEXT), CAST(? AS TEXT), CAST(? AS TEXT)\n)\nRETURNING ordinal\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub operation_id: &'a str,
        pub purpose: &'a str,
        pub captured_ms: i64,
        pub selection: &'a str,
        pub effective_model: Option<&'a str>,
        pub instructions: Option<&'a str>,
        pub input: Option<&'a str>,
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
                            .bind(Clone::clone(&self.operation_id))
                            .bind(Clone::clone(&self.purpose))
                            .bind(Clone::clone(&self.captured_ms))
                            .bind(Clone::clone(&self.selection))
                            .bind(
                                match &self.effective_model {
                                    Option::Some(v) => Option::Some(Clone::clone(v)),
                                    Option::None => Option::None,
                                },
                            )
                            .bind(
                                match &self.instructions {
                                    Option::Some(v) => Option::Some(Clone::clone(v)),
                                    Option::None => Option::None,
                                },
                            )
                            .bind(
                                match &self.input {
                                    Option::Some(v) => Option::Some(Clone::clone(v)),
                                    Option::None => Option::None,
                                },
                            )
                            .fetch(db),
                        SQL,
                    )
                    .await?,
            )
        }
    }
}
pub mod insert_raw_event {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/insert_raw_event.sql"),
        "INSERT INTO context_raw_events (operation_id, seq, event)\nVALUES (:operation_id, :seq, :event)\n"),
        "insert_raw_event.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO context_raw_events (operation_id, seq, event)\nVALUES (?, ?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub operation_id: &'a str,
        pub seq: i64,
        pub event: &'a str,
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
                    .bind(Clone::clone(&self.operation_id))
                    .bind(Clone::clone(&self.seq))
                    .bind(Clone::clone(&self.event))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod insert_raw_operation {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/insert_raw_operation.sql"),
        "INSERT INTO context_raw_operations (operation_id, runtime, closed)\nVALUES (:operation_id, :runtime, :closed)\n"),
        "insert_raw_operation.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO context_raw_operations (operation_id, runtime, closed)\nVALUES (?, ?, ?)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub operation_id: &'a str,
        pub runtime: &'a str,
        pub closed: i64,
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
                    .bind(Clone::clone(&self.operation_id))
                    .bind(Clone::clone(&self.runtime))
                    .bind(Clone::clone(&self.closed))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod prepared_input {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/prepared_input.sql"),
        "SELECT CAST(json_object(\n    'purpose', purpose, 'captured_ms', captured_ms, 'selection', json(selection),\n    'effective_model', effective_model, 'host_instructions', instructions,\n    'adapter_input', json(input), 'usage', json(usage),\n    'instruction_delivery', d.instruction_delivery,\n    'instruction_refresh_reason', d.instruction_refresh_reason,\n    'session_transition', d.session_transition\n) AS TEXT) AS prepared_input\nFROM conversation_context_inputs i\nLEFT JOIN conversation_context_delivery d ON d.input_ordinal = i.ordinal\nWHERE i.operation_id = :operation_id\nORDER BY i.ordinal DESC\nLIMIT 1\n"),
        "prepared_input.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT CAST(json_object(\n    'purpose', purpose, 'captured_ms', captured_ms, 'selection', json(selection),\n    'effective_model', effective_model, 'host_instructions', instructions,\n    'adapter_input', json(input), 'usage', json(usage),\n    'instruction_delivery', d.instruction_delivery,\n    'instruction_refresh_reason', d.instruction_refresh_reason,\n    'session_transition', d.session_transition\n) AS TEXT) AS prepared_input\nFROM conversation_context_inputs i\nLEFT JOIN conversation_context_delivery d ON d.input_ordinal = i.ordinal\nWHERE i.operation_id = ?\nORDER BY i.ordinal DESC\nLIMIT 1\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub operation_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub prepared_input: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { prepared_input: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.operation_id))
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
pub mod raw_events {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/raw_events.sql"),
        "SELECT event\nFROM context_raw_events\nWHERE operation_id = :operation_id AND seq > :after\nORDER BY seq\nLIMIT 33\n"),
        "raw_events.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT event\nFROM context_raw_events\nWHERE operation_id = ? AND seq > ?\nORDER BY seq\nLIMIT 33\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub operation_id: &'a str,
        pub after: i64,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub event: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { event: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Vec<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                .bind(Clone::clone(&self.operation_id))
                .bind(Clone::clone(&self.after))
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
                    .bind(Clone::clone(&self.operation_id))
                    .bind(Clone::clone(&self.after))
                    .fetch(db),
                __reylo_decode,
            )
        }
    }
}
pub mod raw_known {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/raw_known.sql"),
        "SELECT CAST(runtime AS TEXT) AS runtime, CAST(typeof(runtime) AS TEXT) AS runtime_type\nFROM (\n    SELECT json_extract(selection,'$.agent_id') AS runtime FROM conversation_context_inputs WHERE operation_id=:operation_id\n    UNION ALL SELECT json_extract(coalesce(m.selection,k.selection_json),'$.configuration.agent_id')\n     FROM worker_runs w LEFT JOIN worker_operation_models m USING(operation_id) LEFT JOIN worker_control k ON k.attempt_id=w.attempt_id WHERE w.operation_id=:operation_id\n    UNION ALL SELECT json_extract(selection,'$.configuration.agent_id') FROM specify_turns WHERE turn_id=:operation_id\n    UNION ALL SELECT json_extract(a.selection_json,'$.configuration.agent_id') FROM mission_attempts m\n     JOIN mission_approvals a USING(mission_id) WHERE m.attempt_id=:operation_id\n    UNION ALL SELECT json_extract(s.selection_json,'$.configuration.agent_id') FROM plan_turns p\n     LEFT JOIN plan_answer_selections s USING(request_id) WHERE p.request_id=:operation_id\n    UNION ALL SELECT json_extract(s.selection_json,'$.configuration.agent_id') FROM captain_attempts c\n     LEFT JOIN plan_answer_selections s ON s.request_id=c.logical_id WHERE c.attempt_id=:operation_id\n    UNION ALL SELECT coalesce(json_extract(n.selection,'$.configuration.agent_id'),json_extract(m.selection_json,'$.configuration.agent_id'))\n     FROM verify_runs v LEFT JOIN verify_native_attempts n USING(run_id) LEFT JOIN verify_chat_attempts a USING(run_id)\n     LEFT JOIN verify_chat_messages m ON m.ordinal=a.ordinal WHERE v.run_id=:operation_id\n    UNION ALL SELECT json_extract(s.selection_json,'$.configuration.agent_id') FROM subagent_attempts a\n     JOIN subagent_assignments s USING(child_id) WHERE a.attempt_id=:operation_id\n    UNION ALL SELECT json_extract(s.selection,'$.configuration.agent_id') FROM assessment_attempts a\n     JOIN assessment_sessions s ON s.id=a.session WHERE a.id=:operation_id\n    UNION ALL SELECT json_extract(h.value,'$.selection.configuration.agent_id') FROM project_onboarding o,\n     json_each(o.document,'$.history') h WHERE json_extract(h.value,'$.turn_id')=:operation_id OR EXISTS(\n     SELECT 1 FROM json_each(h.value,'$.continuation_ids') ids WHERE ids.value=:operation_id)\n    UNION ALL SELECT NULL FROM project_onboarding WHERE json_extract(document,'$.attempt')=:operation_id\n)\nLIMIT 1\n"),
        "raw_known.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT CAST(runtime AS TEXT) AS runtime, CAST(typeof(runtime) AS TEXT) AS runtime_type\nFROM (\n    SELECT json_extract(selection,'$.agent_id') AS runtime FROM conversation_context_inputs WHERE operation_id=?\n    UNION ALL SELECT json_extract(coalesce(m.selection,k.selection_json),'$.configuration.agent_id')\n     FROM worker_runs w LEFT JOIN worker_operation_models m USING(operation_id) LEFT JOIN worker_control k ON k.attempt_id=w.attempt_id WHERE w.operation_id=?\n    UNION ALL SELECT json_extract(selection,'$.configuration.agent_id') FROM specify_turns WHERE turn_id=?\n    UNION ALL SELECT json_extract(a.selection_json,'$.configuration.agent_id') FROM mission_attempts m\n     JOIN mission_approvals a USING(mission_id) WHERE m.attempt_id=?\n    UNION ALL SELECT json_extract(s.selection_json,'$.configuration.agent_id') FROM plan_turns p\n     LEFT JOIN plan_answer_selections s USING(request_id) WHERE p.request_id=?\n    UNION ALL SELECT json_extract(s.selection_json,'$.configuration.agent_id') FROM captain_attempts c\n     LEFT JOIN plan_answer_selections s ON s.request_id=c.logical_id WHERE c.attempt_id=?\n    UNION ALL SELECT coalesce(json_extract(n.selection,'$.configuration.agent_id'),json_extract(m.selection_json,'$.configuration.agent_id'))\n     FROM verify_runs v LEFT JOIN verify_native_attempts n USING(run_id) LEFT JOIN verify_chat_attempts a USING(run_id)\n     LEFT JOIN verify_chat_messages m ON m.ordinal=a.ordinal WHERE v.run_id=?\n    UNION ALL SELECT json_extract(s.selection_json,'$.configuration.agent_id') FROM subagent_attempts a\n     JOIN subagent_assignments s USING(child_id) WHERE a.attempt_id=?\n    UNION ALL SELECT json_extract(s.selection,'$.configuration.agent_id') FROM assessment_attempts a\n     JOIN assessment_sessions s ON s.id=a.session WHERE a.id=?\n    UNION ALL SELECT json_extract(h.value,'$.selection.configuration.agent_id') FROM project_onboarding o,\n     json_each(o.document,'$.history') h WHERE json_extract(h.value,'$.turn_id')=? OR EXISTS(\n     SELECT 1 FROM json_each(h.value,'$.continuation_ids') ids WHERE ids.value=?)\n    UNION ALL SELECT NULL FROM project_onboarding WHERE json_extract(document,'$.attempt')=?\n)\nLIMIT 1\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub operation_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub runtime: Option<String>,
        pub runtime_type: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<String, _>(row, 1)?;
        Result::Ok(Row {
            runtime: __reylo_0,
            runtime_type: __reylo_1,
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
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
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
pub mod raw_runtime {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/raw_runtime.sql"),
        "SELECT runtime\nFROM context_raw_operations\nWHERE operation_id = :operation_id\n"),
        "raw_runtime.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT runtime\nFROM context_raw_operations\nWHERE operation_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub operation_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub runtime: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { runtime: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.operation_id))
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
pub mod start_tool {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/start_tool.sql"),
        "INSERT INTO conversation_context_tools\n    (input_ordinal, tool, started_ms, arguments, status)\nSELECT ordinal, :tool::text, :started_ms::integer, :arguments::nullable(text), 'running'\nFROM conversation_context_inputs\nWHERE operation_id = :operation_id\nORDER BY ordinal DESC\nLIMIT 1\nRETURNING ordinal\n"),
        "start_tool.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "INSERT INTO conversation_context_tools\n    (input_ordinal, tool, started_ms, arguments, status)\nSELECT ordinal, CAST(? AS TEXT), CAST(? AS INTEGER), CAST(? AS TEXT), 'running'\nFROM conversation_context_inputs\nWHERE operation_id = ?\nORDER BY ordinal DESC\nLIMIT 1\nRETURNING ordinal\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub tool: &'a str,
        pub started_ms: i64,
        pub arguments: Option<&'a str>,
        pub operation_id: &'a str,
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
                        .bind(Clone::clone(&self.tool))
                        .bind(Clone::clone(&self.started_ms))
                        .bind(
                            match &self.arguments {
                                Option::Some(v) => Option::Some(Clone::clone(v)),
                                Option::None => Option::None,
                            },
                        )
                        .bind(Clone::clone(&self.operation_id))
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
pub mod transcript {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/transcript.sql"),
        "SELECT CAST(json_object('role','captain','user',user_text,'assistant',assistant_text,'state',status,'error',error_code) AS TEXT) AS transcript\n  FROM plan_turns WHERE request_id=:operation_id\nUNION ALL\nSELECT json_object('role','leader','user',prompt,'assistant',reply,'state',state,'error',error)\n  FROM specify_turns WHERE turn_id=:operation_id\nUNION ALL\nSELECT json_object('role','leader','assistant',reply,'state',state,'error',error_code)\n  FROM mission_attempts WHERE attempt_id=:operation_id\nUNION ALL\nSELECT json_object('role','worker','attempt_id',w.attempt_id,'user',m.text,'assistant',w.output,\n                   'state',m.status,'dispatch',w.dispatch,'reaped',json(iif(w.reaped=1,'true','false')),'error',w.error_code)\n  FROM worker_runs w LEFT JOIN worker_chat_messages m ON m.operation_id=w.operation_id\n  WHERE w.operation_id=:operation_id\nUNION ALL\nSELECT json_object('role','verify','user',m.text,'assistant',v.partial_text,\n                   'state',v.state,'dispatch',v.dispatch,'error',v.error_code)\n  FROM verify_runs v LEFT JOIN verify_chat_attempts a ON a.run_id=v.run_id\n  LEFT JOIN verify_chat_messages m ON m.ordinal=a.ordinal WHERE v.run_id=:operation_id\nLIMIT 1\n"),
        "transcript.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT CAST(json_object('role','captain','user',user_text,'assistant',assistant_text,'state',status,'error',error_code) AS TEXT) AS transcript\n  FROM plan_turns WHERE request_id=?\nUNION ALL\nSELECT json_object('role','leader','user',prompt,'assistant',reply,'state',state,'error',error)\n  FROM specify_turns WHERE turn_id=?\nUNION ALL\nSELECT json_object('role','leader','assistant',reply,'state',state,'error',error_code)\n  FROM mission_attempts WHERE attempt_id=?\nUNION ALL\nSELECT json_object('role','worker','attempt_id',w.attempt_id,'user',m.text,'assistant',w.output,\n                   'state',m.status,'dispatch',w.dispatch,'reaped',json(iif(w.reaped=1,'true','false')),'error',w.error_code)\n  FROM worker_runs w LEFT JOIN worker_chat_messages m ON m.operation_id=w.operation_id\n  WHERE w.operation_id=?\nUNION ALL\nSELECT json_object('role','verify','user',m.text,'assistant',v.partial_text,\n                   'state',v.state,'dispatch',v.dispatch,'error',v.error_code)\n  FROM verify_runs v LEFT JOIN verify_chat_attempts a ON a.run_id=v.run_id\n  LEFT JOIN verify_chat_messages m ON m.ordinal=a.ordinal WHERE v.run_id=?\nLIMIT 1\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub operation_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub transcript: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { transcript: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
                        .bind(Clone::clone(&self.operation_id))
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
pub mod update_usage {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/update_usage.sql"),
        "UPDATE conversation_context_inputs SET usage = :usage\nWHERE ordinal = (\n    SELECT max(ordinal) FROM conversation_context_inputs WHERE operation_id = :operation_id\n)\n"),
        "update_usage.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "UPDATE conversation_context_inputs SET usage = ?\nWHERE ordinal = (\n    SELECT max(ordinal) FROM conversation_context_inputs WHERE operation_id = ?\n)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub usage: Option<&'a str>,
        pub operation_id: &'a str,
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
                        match &self.usage {
                            Option::Some(v) => Option::Some(Clone::clone(v)),
                            Option::None => Option::None,
                        },
                    )
                    .bind(Clone::clone(&self.operation_id))
                    .execute(db)
                    .await?
                    .rows_affected(),
            )
        }
    }
}
pub mod worker_activity {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/worker_activity.sql"),
        "SELECT CAST(json_object('started_ms', r.started_ms, 'ended_ms', r.ended_ms, 'tools', json((\n    SELECT json_group_array(json_object('id', ordinal, 'kind', kind, 'path', path, 'status', status) ORDER BY ordinal)\n    FROM worker_activity_tools WHERE operation_id = r.operation_id\n))) AS TEXT) AS worker_activity\nFROM worker_activity_runs r\nWHERE r.operation_id = :operation_id\n"),
        "worker_activity.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT CAST(json_object('started_ms', r.started_ms, 'ended_ms', r.ended_ms, 'tools', json((\n    SELECT json_group_array(json_object('id', ordinal, 'kind', kind, 'path', path, 'status', status) ORDER BY ordinal)\n    FROM worker_activity_tools WHERE operation_id = r.operation_id\n))) AS TEXT) AS worker_activity\nFROM worker_activity_runs r\nWHERE r.operation_id = ?\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub operation_id: &'a str,
    }
    /// The query, built from its parameters and run with `run`: another name for `Params`,
    /// so that `get_user::Query { id: 2 }.run(&pool)` reads as the query it runs.
    pub use Params as Query;
    /// One row of the statement's result.
    #[derive(Debug, Clone, PartialEq)]
    #[derive(reylo::serde::Serialize)]
    #[serde(crate = "::reylo::serde")]
    pub struct Row {
        pub worker_activity: String,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<String, _>(row, 0)?;
        Result::Ok(Row { worker_activity: __reylo_0 })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Option<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            match reylo::__private::at_most_one(
                    reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                        .bind(Clone::clone(&self.operation_id))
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
pub mod worker_attempt_exists {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/worker_attempt_exists.sql"),
        "SELECT 1 AS present\nFROM lifecycle_worker_attempts\nWHERE attempt_id = :attempt_id\nLIMIT 1\n"),
        "worker_attempt_exists.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT 1 AS present\nFROM lifecycle_worker_attempts\nWHERE attempt_id = ?\nLIMIT 1\n";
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
        pub present: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<i64, _>(row, 0)?;
        Result::Ok(Row { present: __reylo_0 })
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
pub mod worker_operations {
    const _: () = assert!(
        reylo::__private::same_text(include_str!("context_queries/worker_operations.sql"),
        "SELECT operation_id, generation\nFROM worker_runs\nWHERE attempt_id = :attempt_id AND generation > :after\nORDER BY generation\nLIMIT :limit::integer\n"),
        "worker_operations.sql changed after its module was written: run `reylo generate:rust-sqlx` again"
    );
    /// The statement as it is sent, its parameters written as the database's own placeholders.
    pub const SQL: &str = "SELECT operation_id, generation\nFROM worker_runs\nWHERE attempt_id = ? AND generation > ?\nORDER BY generation\nLIMIT CAST(? AS INTEGER)\n";
    #[derive(Debug, Clone)]
    pub struct Params<'a> {
        pub attempt_id: &'a str,
        pub after: i64,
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
        pub operation_id: Option<String>,
        pub generation: i64,
    }
    #[allow(clippy::useless_conversion)]
    fn __reylo_decode(
        row: &reylo::sqlx::sqlite::SqliteRow,
    ) -> Result<Row, reylo::sqlx::Error> {
        let __reylo_0 = reylo::sqlx::Row::try_get::<Option<String>, _>(row, 0)?;
        let __reylo_1 = reylo::sqlx::Row::try_get::<i64, _>(row, 1)?;
        Result::Ok(Row {
            operation_id: __reylo_0,
            generation: __reylo_1,
        })
    }
    impl<'a> Params<'a> {
        /// Runs the statement on a pool, a connection or a transaction.
        pub async fn run<'e, E>(&self, db: E) -> reylo::sqlx::Result<Vec<Row>>
        where
            E: reylo::sqlx::Executor<'e, Database = reylo::sqlx::Sqlite>,
        {
            reylo::sqlx::query::<reylo::sqlx::Sqlite>(SQL)
                .bind(Clone::clone(&self.attempt_id))
                .bind(Clone::clone(&self.after))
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
                    .bind(Clone::clone(&self.attempt_id))
                    .bind(Clone::clone(&self.after))
                    .bind(Clone::clone(&self.limit))
                    .fetch(db),
                __reylo_decode,
            )
        }
    }
}
