CREATE TABLE IF NOT EXISTS conversation_tool_calls (
    scope TEXT NOT NULL CHECK(scope IN ('plan','specify')),
    turn_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK(ordinal BETWEEN 1 AND 65),
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 64),
    started_ms INTEGER NOT NULL CHECK(started_ms >= 0),
    ended_ms INTEGER CHECK(ended_ms >= started_ms),
    failed INTEGER CHECK(failed IN (0,1)),
    PRIMARY KEY(scope,turn_id,ordinal)
) STRICT;
