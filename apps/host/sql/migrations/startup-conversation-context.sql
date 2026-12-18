CREATE TABLE IF NOT EXISTS conversation_context_inputs (
    ordinal INTEGER PRIMARY KEY,
    operation_id TEXT NOT NULL,
    purpose TEXT NOT NULL,
    captured_ms INTEGER NOT NULL,
    selection TEXT NOT NULL CHECK(json_valid(selection)),
    effective_model TEXT,
    instructions TEXT,
    input TEXT CHECK(input IS NULL OR json_valid(input)),
    usage TEXT CHECK(usage IS NULL OR json_valid(usage))
) STRICT;
CREATE INDEX IF NOT EXISTS conversation_context_operation
    ON conversation_context_inputs(operation_id, ordinal);

CREATE TABLE IF NOT EXISTS conversation_context_tools (
    ordinal INTEGER PRIMARY KEY,
    input_ordinal INTEGER NOT NULL REFERENCES conversation_context_inputs(ordinal) ON DELETE CASCADE,
    tool TEXT NOT NULL,
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    arguments TEXT CHECK(arguments IS NULL OR json_valid(arguments)),
    result TEXT CHECK(result IS NULL OR json_valid(result)),
    status TEXT NOT NULL CHECK(status IN ('running', 'completed', 'failed', 'interrupted'))
) STRICT;
CREATE INDEX IF NOT EXISTS conversation_context_tool_history
    ON conversation_context_tools(input_ordinal, ordinal);
