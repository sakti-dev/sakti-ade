CREATE TABLE mission_explore_reports (
    mission_id TEXT NOT NULL REFERENCES mission_approvals(mission_id),
    worker_id TEXT NOT NULL REFERENCES subagent_runs(id),
    attempt_id TEXT NOT NULL REFERENCES subagent_attempts(attempt_id),
    PRIMARY KEY(mission_id,worker_id)
) STRICT;
CREATE TABLE proposal_explore_reports (
    proposal_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    worker_id TEXT NOT NULL REFERENCES subagent_runs(id),
    attempt_id TEXT NOT NULL REFERENCES subagent_attempts(attempt_id),
    PRIMARY KEY(proposal_id,revision,worker_id),
    FOREIGN KEY(proposal_id,revision) REFERENCES mission_revisions(proposal_id,revision)
) STRICT;
