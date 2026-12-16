CREATE TABLE IF NOT EXISTS worker_activity_runs (
    operation_id TEXT PRIMARY KEY REFERENCES worker_runs(operation_id) ON DELETE CASCADE,
    started_ms INTEGER NOT NULL CHECK(started_ms >= 0),
    ended_ms INTEGER CHECK(ended_ms >= started_ms)
) STRICT;
CREATE TABLE IF NOT EXISTS worker_activity_tools (
    operation_id TEXT NOT NULL REFERENCES worker_activity_runs(operation_id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL CHECK(ordinal BETWEEN 1 AND 512),
    kind TEXT NOT NULL CHECK(kind IN ('read','edit','write','search','command','other')),
    path TEXT CHECK(path IS NULL OR length(CAST(path AS BLOB)) BETWEEN 1 AND 256),
    status TEXT NOT NULL CHECK(status IN ('running','completed','failed')),
    PRIMARY KEY(operation_id, ordinal)
) STRICT;
