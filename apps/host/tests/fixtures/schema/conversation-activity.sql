CREATE TABLE IF NOT EXISTS conversation_tool_calls (
    scope TEXT NOT NULL CHECK(scope IN ('plan','onboarding','specify','worker','verify','subagent')),
    turn_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL CHECK(ordinal BETWEEN 1 AND 65),
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 64),
    started_ms INTEGER NOT NULL CHECK(started_ms >= 0),
    ended_ms INTEGER CHECK(ended_ms >= started_ms),
    failed INTEGER CHECK(failed IN (0,1)),
    kind TEXT CHECK(kind IS NULL OR kind IN ('read','edit','write','search','command','other')),
    path TEXT,
    parent_script_id TEXT,
    project TEXT,
    target_summary TEXT,
    detail_preview TEXT,
    duration_ms INTEGER CHECK(duration_ms IS NULL OR duration_ms >= 0),
    parallel_group TEXT,
    pending_approval INTEGER CHECK(pending_approval IS NULL OR pending_approval IN (0,1)),
    PRIMARY KEY(scope,turn_id,ordinal)
) STRICT;
