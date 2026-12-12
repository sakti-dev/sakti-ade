-- Host migration 10, after the frozen lifecycle schema. No implicit migration on open.
CREATE TABLE worker_modes (
    build_id TEXT PRIMARY KEY REFERENCES lifecycle_state(build_id),
    mode TEXT NOT NULL CHECK(mode IN ('ask_for_approval','accept_edits','full_access'))
);
CREATE TABLE worker_commands (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY(mission_id,request_id)
);
-- Resume All is independently replayable while the common restart gate is still closed.
CREATE TABLE worker_resumes (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    PRIMARY KEY(mission_id,request_id)
);
CREATE TABLE worker_control (
    attempt_id TEXT PRIMARY KEY REFERENCES lifecycle_worker_attempts(attempt_id),
    selection_json TEXT NOT NULL,
    intent TEXT CHECK(intent IN ('pause','cancel','retry','resume')),
    checkpoint TEXT CHECK(length(CAST(checkpoint AS BLOB)) BETWEEN 1 AND 4096),
    permission_id TEXT,
    safe INTEGER NOT NULL DEFAULT 1 CHECK(safe IN (0,1))
);
CREATE TABLE worker_runs (
    operation_id TEXT PRIMARY KEY,
    attempt_id TEXT NOT NULL REFERENCES worker_control(attempt_id),
    generation INTEGER NOT NULL CHECK(generation>0),
    dispatch TEXT NOT NULL CHECK(dispatch IN ('not_dispatched','unknown','dispatched')),
    reaped INTEGER NOT NULL DEFAULT 0 CHECK(reaped IN (0,1)),
    process_group INTEGER CHECK(process_group>1),
    error_code TEXT,
    output TEXT NOT NULL DEFAULT '' CHECK(length(CAST(output AS BLOB))<=32768),
    UNIQUE(attempt_id,generation)
);
CREATE UNIQUE INDEX worker_one_unreaped ON worker_runs(attempt_id) WHERE reaped=0;
CREATE TABLE worker_permissions (
    permission_id TEXT PRIMARY KEY,
    attempt_id TEXT NOT NULL REFERENCES worker_control(attempt_id),
    operation_id TEXT NOT NULL UNIQUE REFERENCES worker_runs(operation_id),
    summary TEXT NOT NULL CHECK(length(CAST(summary AS BLOB)) BETWEEN 1 AND 1024),
    decision TEXT CHECK(decision IN ('allow','deny')),
    applied_by TEXT UNIQUE REFERENCES worker_runs(operation_id)
);
