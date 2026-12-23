-- The Host applies this migration while holding its process lock.
CREATE TABLE mission_proposals (
    sequence INTEGER PRIMARY KEY,
    proposal_id TEXT UNIQUE NOT NULL,
    origin_id TEXT UNIQUE NOT NULL,
    current_revision INTEGER NOT NULL CHECK(current_revision BETWEEN 1 AND 4294967295)
);
CREATE TABLE mission_revisions (
    proposal_id TEXT NOT NULL REFERENCES mission_proposals(proposal_id),
    revision INTEGER NOT NULL CHECK(revision BETWEEN 1 AND 4294967295),
    draft_json TEXT NOT NULL,
    evidence_json TEXT NOT NULL,
    PRIMARY KEY(proposal_id, revision)
);
-- The unique row IS the approval: selection, revision, brief and conversation never change.
CREATE TABLE mission_approvals (
    sequence INTEGER PRIMARY KEY,
    mission_id TEXT UNIQUE NOT NULL,
    proposal_id TEXT UNIQUE NOT NULL,
    revision INTEGER NOT NULL,
    conversation_id TEXT UNIQUE NOT NULL,
    brief_json TEXT NOT NULL,
    selection_json TEXT NOT NULL,
    FOREIGN KEY(proposal_id, revision) REFERENCES mission_revisions(proposal_id, revision)
);
CREATE TABLE mission_members (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    ordinal INTEGER NOT NULL,
    project_id TEXT NOT NULL,
    project_json TEXT NOT NULL,
    PRIMARY KEY(mission_id, ordinal),
    UNIQUE(mission_id, project_id)
);
CREATE TABLE mission_attempts (
    sequence INTEGER PRIMARY KEY,
    attempt_id TEXT UNIQUE NOT NULL,
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    state TEXT NOT NULL CHECK(state IN ('queued','running','failed','completed','interrupted')),
    reply TEXT NOT NULL DEFAULT '',
    error_code TEXT,
    CHECK((state IN ('queued','running','completed') AND error_code IS NULL)
       OR (state='interrupted' AND error_code='host_interrupted' AND error_code IS NOT NULL)
       OR (state='failed' AND error_code IS NOT NULL))
);
CREATE UNIQUE INDEX mission_one_active_attempt ON mission_attempts(mission_id) WHERE state IN ('queued','running');
CREATE INDEX mission_attempt_history ON mission_attempts(mission_id, sequence);
CREATE INDEX mission_queued_attempts ON mission_attempts(sequence) WHERE state='queued';
CREATE TABLE mission_operations (
    request_id TEXT PRIMARY KEY NOT NULL,
    operation TEXT NOT NULL,
    target TEXT NOT NULL,
    payload TEXT NOT NULL,
    result_id TEXT NOT NULL
);
