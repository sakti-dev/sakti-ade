-- Migration 10, after lifecycle_schema. One row is one user authorization, not a retry loop.
CREATE TABLE mission_merge_operations (
    seq INTEGER PRIMARY KEY,
    operation_id TEXT NOT NULL UNIQUE,
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL REFERENCES lifecycle_state(build_id),
    review_id TEXT NOT NULL REFERENCES lifecycle_reviews(review_id),
    repair_project TEXT,
    authority TEXT NOT NULL,
    claimed_version INTEGER NOT NULL,
    state TEXT NOT NULL CHECK(state IN
        ('queued','running','recovering','needs_attention','awaiting_approval','done')),
    reason TEXT,
    UNIQUE(mission_id,request_id),
    FOREIGN KEY(build_id,repair_project) REFERENCES build_members(build_id,project_id)
);
CREATE UNIQUE INDEX mission_merge_owner ON mission_merge_operations(build_id)
    WHERE state IN ('queued','running','recovering');

-- Each operation gets fresh entries. Never replace a conflict, repair receipt or past merge.
CREATE TABLE mission_merge_steps (
    seq INTEGER PRIMARY KEY,
    operation_id TEXT NOT NULL REFERENCES mission_merge_operations(operation_id),
    project_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN
        ('merging','merged','conflict','repairing','accepted','aborted','uncertain','failed')),
    candidate TEXT,
    checkout_json TEXT,
    evidence_json TEXT,
    error_code TEXT,
    UNIQUE(operation_id,project_id),
    CHECK(state NOT IN ('merging','merged') OR (candidate IS NOT NULL AND checkout_json IS NOT NULL)),
    CHECK(state NOT IN ('conflict','accepted','repairing') OR evidence_json IS NOT NULL)
);
CREATE TRIGGER mission_merge_step_final BEFORE UPDATE ON mission_merge_steps
WHEN OLD.state NOT IN ('merging','repairing')
BEGIN SELECT RAISE(ABORT,'immutable merge outcome'); END;
