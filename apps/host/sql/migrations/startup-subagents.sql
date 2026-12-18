CREATE TABLE IF NOT EXISTS subagent_runs (
    id TEXT PRIMARY KEY,
    parent_scope TEXT NOT NULL,
    parent_id TEXT NOT NULL,
    parent_ordinal INTEGER,
    preset TEXT NOT NULL,
    arguments TEXT NOT NULL,
    title TEXT NOT NULL,
    task TEXT NOT NULL,
    reply TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL CHECK(status IN ('running','completed','failed','interrupted')),
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    result_json TEXT,
    UNIQUE(parent_scope,parent_id,preset,arguments),
    UNIQUE(parent_scope,parent_id,parent_ordinal)
) STRICT;
