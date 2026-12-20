-- A durable accepted result owns exactly one continuation. No startup replay.
CREATE TABLE IF NOT EXISTS workspace_recovery_requests (
    request_id TEXT PRIMARY KEY, targets TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS workspace_recovery_results (
    request_id TEXT NOT NULL REFERENCES workspace_recovery_requests(request_id),
    mission_id TEXT NOT NULL, attempt_id TEXT NOT NULL,
    outcome TEXT NOT NULL CHECK(outcome IN ('resumed','stale','blocked')), reason TEXT,
    PRIMARY KEY(request_id,mission_id)
) STRICT;
CREATE UNIQUE INDEX IF NOT EXISTS workspace_recovery_claim
    ON workspace_recovery_results(mission_id,attempt_id) WHERE outcome='resumed';

-- Neither a missing reply nor a checkpoint from an earlier turn proves that
-- the interrupted prompt was never accepted. Preserve its partial transcript.
UPDATE project_onboarding SET document=json_set(document,'$.state','failed',
    '$.restart_interrupted',json('true'),'$.notice',
    'Host restarted before this turn settled. Review recovery before continuing.')
WHERE json_extract(document,'$.state')='running';
