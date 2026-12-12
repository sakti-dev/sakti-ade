-- Host migration 8 -> 9, inside the existing locked startup transaction.
-- Build ID is historical evidence; a later Build must not orphan the outbox.
CREATE TABLE mission_diff_incidents (
    sequence INTEGER PRIMARY KEY,
    incident_id TEXT NOT NULL UNIQUE,
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    project_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN ('worktree_unavailable','base_unavailable')),
    active INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0,1))
);
CREATE UNIQUE INDEX mission_diff_one_active
    ON mission_diff_incidents(mission_id, project_id) WHERE active=1;
CREATE INDEX mission_diff_history
    ON mission_diff_incidents(mission_id, project_id, sequence);

-- Row presence means pending. Recovery never consumes a notification.
CREATE TABLE mission_diff_pending_wakes (
    sequence INTEGER PRIMARY KEY,
    incident_id TEXT NOT NULL UNIQUE REFERENCES mission_diff_incidents(incident_id)
);
