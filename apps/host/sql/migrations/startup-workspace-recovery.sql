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

-- Keep the legacy table shape: a target's role lives in its frozen request.
-- Writers still must recheck the exact role, target, attempt and owner before
-- admission. This insert fence additionally rejects a result for another attempt.
CREATE TRIGGER IF NOT EXISTS workspace_recovery_exact_result
BEFORE INSERT ON workspace_recovery_results
WHEN NOT EXISTS (
    SELECT 1 FROM workspace_recovery_requests q, json_each(q.targets) j
    WHERE q.request_id=NEW.request_id
      AND json_extract(j.value,'$.mission_id')=NEW.mission_id
      AND json_extract(j.value,'$.attempt_id')=NEW.attempt_id
      AND json_extract(j.value,'$.scope') IN ('onboarding','captain','leader','worker','verify','subagent','assessment')
)
OR (NEW.outcome='resumed' AND NEW.reason IS NOT NULL)
OR (NEW.outcome IN ('blocked','stale') AND (NEW.reason IS NULL OR length(trim(NEW.reason))=0))
BEGIN
    SELECT RAISE(ABORT,'invalid workspace recovery result');
END;

-- Neither a missing reply nor a checkpoint from an earlier turn proves that
-- the interrupted prompt was never accepted. Preserve its partial transcript.
UPDATE project_onboarding SET document=json_set(document,'$.state','failed',
    '$.restart_interrupted',json('true'),'$.notice',
    'Host restarted during this turn. Send a new message to continue with the saved draft.')
WHERE json_extract(document,'$.state')='running';
