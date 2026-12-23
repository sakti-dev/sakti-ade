-- Migration 10, after the frozen schema. Keep the complete history, including
-- losing intents: a request must never turn an uncertain write into a success.
CREATE TABLE wi_operations (
    seq INTEGER PRIMARY KEY,
    operation_id TEXT UNIQUE NOT NULL,
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL REFERENCES lifecycle_completed_attempts(attempt_id),
    evidence TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN
        ('checking','applying','recovering','integrated','needs_attention','conflict')),
    before_oid TEXT,
    candidate TEXT,
    error_code TEXT CHECK(error_code IN
        ('host_interrupted','stale_state','integration_conflict','worktree_changed','unproven_result')),
    CHECK((state IN ('conflict','needs_attention')) = (error_code IS NOT NULL)),
    CHECK(state NOT IN ('applying','recovering','integrated')
        OR (before_oid IS NOT NULL AND candidate IS NOT NULL)),
    FOREIGN KEY(attempt_id,build_id,slice_id,project_id)
        REFERENCES lifecycle_worker_attempts(attempt_id,build_id,slice_id,project_id)
);
CREATE UNIQUE INDEX wi_project_owner ON wi_operations(project_id)
    WHERE state IN ('checking','applying','recovering');
CREATE INDEX wi_history ON wi_operations(attempt_id,seq);
CREATE TABLE wi_retries (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    previous TEXT NOT NULL UNIQUE REFERENCES wi_operations(operation_id),
    expected_tip TEXT NOT NULL,
    evidence TEXT NOT NULL,
    PRIMARY KEY(mission_id,request_id)
);
CREATE TABLE wi_resumes (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL REFERENCES lifecycle_state(build_id),
    PRIMARY KEY(mission_id,request_id)
);

-- Do not count a historical completion with the same slice ID as current.
CREATE VIEW wi_current AS
    SELECT a.*, c.result_commit, b.mission_id, q.operation_id, q.state AS status,
           q.error_code AS failure, r.expected_tip, i.attempt_id AS winner,
           i.previous_mission_commit, i.mission_commit
    FROM lifecycle_worker_attempts a
    JOIN lifecycle_current_workers w USING(attempt_id,build_id,slice_id,project_id)
    JOIN lifecycle_completed_attempts c USING(attempt_id)
    JOIN build_authorizations b USING(build_id)
    JOIN mission_delivery_gate g USING(mission_id,build_id)
    LEFT JOIN wi_operations q ON q.seq=(
        SELECT max(seq) FROM wi_operations WHERE attempt_id=a.attempt_id)
    LEFT JOIN wi_retries r ON r.previous=q.operation_id
    LEFT JOIN lifecycle_integrations i ON i.build_id=a.build_id AND i.slice_id=a.slice_id
    WHERE a.state='completed' AND b.state='ready'
      AND g.spec_revision=b.revision AND g.approved_revision=b.revision;

-- 'dispatching' is already a point of no automatic return. Only an adapter's
-- positive NotDispatched proof allows a bounded retry of the same event ID.
CREATE TABLE wi_delivery (
    seq INTEGER PRIMARY KEY,
    event_id TEXT UNIQUE NOT NULL REFERENCES lifecycle_leader_events(event_id),
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    revision INTEGER NOT NULL,
    selection_json TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN
        ('queued','dispatching','not_dispatched','uncertain','handled')),
    tries INTEGER NOT NULL DEFAULT 0 CHECK(tries BETWEEN 0 AND 2),
    reason TEXT,
    prior_failure TEXT
);
CREATE INDEX wi_delivery_queue ON wi_delivery(state,seq);
CREATE TABLE wi_handled (
    event_id TEXT PRIMARY KEY REFERENCES wi_delivery(event_id),
    dispatch_number INTEGER NOT NULL CHECK(dispatch_number BETWEEN 1 AND 2)
);
