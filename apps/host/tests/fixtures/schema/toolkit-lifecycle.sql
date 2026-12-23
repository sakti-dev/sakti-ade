-- v15 additive feature data. A receipt and its effect commit in a single
-- IMMEDIATE transaction. No generic lifecycle writer, credentials or sessions.
CREATE TABLE IF NOT EXISTS toolkit_slice_changes (
    build_id TEXT NOT NULL, slice_id TEXT NOT NULL,
    action TEXT NOT NULL CHECK(action IN ('cancel','split')),
    round INTEGER NOT NULL CHECK(round>=1),
    replacements TEXT CHECK((action='split')=(replacements IS NOT NULL)),
    PRIMARY KEY(build_id,slice_id)
);
CREATE TABLE IF NOT EXISTS toolkit_receipts (
    operation_id TEXT NOT NULL, tool TEXT NOT NULL, arguments TEXT NOT NULL,
    outcome TEXT NOT NULL, PRIMARY KEY(operation_id,tool,arguments)
);
CREATE TABLE IF NOT EXISTS toolkit_worker_reports (
    operation_id TEXT PRIMARY KEY REFERENCES worker_runs(operation_id),
    attempt_id TEXT NOT NULL REFERENCES lifecycle_worker_attempts(attempt_id),
    report TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS toolkit_worker_todos (
    attempt_id TEXT PRIMARY KEY REFERENCES lifecycle_worker_attempts(attempt_id),
    operation_id TEXT NOT NULL REFERENCES worker_runs(operation_id), items TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS toolkit_leader_turns (
    seq INTEGER PRIMARY KEY, turn_id TEXT NOT NULL UNIQUE,
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    build_id TEXT NOT NULL REFERENCES lifecycle_state(build_id), round INTEGER NOT NULL,
    source_operation TEXT NOT NULL REFERENCES worker_runs(operation_id),
    attempt_id TEXT NOT NULL REFERENCES lifecycle_worker_attempts(attempt_id),
    message TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('queued','running','completed','blocked','interrupted')),
    error_code TEXT
);
CREATE INDEX IF NOT EXISTS toolkit_turn_queue ON toolkit_leader_turns(state,seq);
CREATE TABLE IF NOT EXISTS toolkit_explorations (
    exploration_id TEXT PRIMARY KEY, operation_id TEXT NOT NULL,
    mission_id TEXT REFERENCES mission_approvals(mission_id),
    arguments TEXT NOT NULL, findings TEXT NOT NULL, UNIQUE(operation_id,arguments)
);
-- A prompt may already have been dispatched. Never silently retry it.
UPDATE toolkit_leader_turns SET state='interrupted',error_code='host_interrupted'
WHERE state='running';
