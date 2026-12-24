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

-- Only the child owner advances current_attempt. The public run and parent ordinal never move.
CREATE TABLE IF NOT EXISTS subagent_assignments (
    child_id TEXT PRIMARY KEY REFERENCES subagent_runs(id),
    current_attempt TEXT NOT NULL UNIQUE,
    parent_conversation TEXT NOT NULL,
    parent_stamp TEXT NOT NULL,
    assignment_stamp TEXT NOT NULL,
    policy_stamp TEXT NOT NULL,
    selection_json TEXT NOT NULL CHECK(json_valid(selection_json)),
    mounts TEXT NOT NULL CHECK(json_valid(mounts)),
    cancelled INTEGER NOT NULL DEFAULT 0 CHECK(cancelled IN(0,1))
) STRICT;
CREATE TABLE IF NOT EXISTS subagent_attempts (
    attempt_id TEXT PRIMARY KEY,
    child_id TEXT NOT NULL REFERENCES subagent_assignments(child_id),
    prior TEXT UNIQUE REFERENCES subagent_attempts(attempt_id),
    state TEXT NOT NULL CHECK(state IN ('admitted','executing','pre_offer','ambiguous','cancelled','completed')),
    reply TEXT NOT NULL DEFAULT '',
    final_report TEXT,
    blocker TEXT,
    witness TEXT CHECK(witness IS NULL OR json_valid(witness)),
    checkpoint TEXT CHECK(checkpoint IS NULL OR json_valid(checkpoint)),
    position TEXT CHECK(position IS NULL OR json_valid(position)),
    continuity TEXT CHECK(continuity IS NULL OR json_valid(continuity))
) STRICT;
CREATE INDEX IF NOT EXISTS subagent_attempts_history ON subagent_attempts(child_id);
