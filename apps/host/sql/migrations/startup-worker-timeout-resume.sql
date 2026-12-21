-- A reaped timed-out Worker turn may pin its clean commit without acknowledging
-- the reply. The recovery record distinguishes that pin from a settled turn.
CREATE TABLE IF NOT EXISTS worker_native_timeout_recoveries (
    operation_id TEXT PRIMARY KEY REFERENCES worker_native_dispatches(operation_id),
    clean_oid TEXT NOT NULL CHECK(length(clean_oid) IN (40,64))
);
DROP TRIGGER worker_native_dispatch_guard;
DROP TRIGGER worker_native_boundary_guard;
CREATE TRIGGER worker_native_dispatch_guard BEFORE INSERT ON worker_native_dispatches
WHEN NOT EXISTS (
    SELECT 1 FROM worker_runs r
    WHERE r.attempt_id=NEW.attempt_id AND r.operation_id=NEW.operation_id
      AND r.generation=NEW.generation AND r.dispatch='dispatched'
      AND r.process_group IS NOT NULL AND r.reaped=0 AND r.error_code IS NULL
) OR (NEW.previous_operation IS NULL AND EXISTS (
    SELECT 1 FROM worker_native_dispatches WHERE attempt_id=NEW.attempt_id
)) OR (NEW.previous_operation IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM worker_native_boundaries b JOIN worker_native_dispatches d USING(operation_id)
    LEFT JOIN worker_chat_messages m ON m.attempt_id=b.attempt_id
      AND m.operation_id=NEW.operation_id AND m.status='dispatching'
    LEFT JOIN worker_native_timeout_recoveries t ON t.operation_id=b.operation_id
    WHERE b.attempt_id=NEW.attempt_id AND b.operation_id=NEW.previous_operation
      AND ((t.operation_id IS NULL AND m.operation_id IS NOT NULL)
        OR (t.clean_oid=b.clean_oid AND NEW.origin='native_resume' AND d.adapter IN ('pi','codex','mistral-vibe')
            AND NOT EXISTS(SELECT 1 FROM worker_chat_attempts a WHERE a.attempt_id=b.attempt_id)))
      AND b.generation<NEW.generation AND d.adapter=NEW.adapter
      AND d.fingerprint=NEW.fingerprint
      AND NOT EXISTS (SELECT 1 FROM worker_native_dispatches n
                      WHERE n.attempt_id=b.attempt_id AND n.generation>b.generation)
      AND ((NEW.origin='native_resume' AND NEW.native_id=d.native_id AND NOT EXISTS
               (SELECT 1 FROM worker_native_missing WHERE previous_operation=b.operation_id))
        OR (NEW.origin='transcript_rebuild' AND NEW.native_id!=d.native_id AND EXISTS
               (SELECT 1 FROM worker_native_missing WHERE previous_operation=b.operation_id
                AND attempt_id=NEW.attempt_id AND operation_id=NEW.operation_id AND generation=NEW.generation)))
))
BEGIN SELECT RAISE(ABORT,'invalid native dispatch'); END;
CREATE TRIGGER worker_native_boundary_guard BEFORE INSERT ON worker_native_boundaries
WHEN NOT EXISTS (
    SELECT 1 FROM worker_runs r JOIN worker_chat_attempts a USING(attempt_id)
    LEFT JOIN worker_chat_messages m USING(attempt_id,operation_id)
    WHERE r.attempt_id=NEW.attempt_id AND r.operation_id=NEW.operation_id
      AND r.generation=NEW.generation AND r.reaped=1 AND r.dispatch='dispatched'
      AND r.error_code IS NULL AND r.process_group IS NOT NULL AND a.clean_oid=NEW.clean_oid
      AND a.state IN ('open','closing') AND (m.seq IS NULL OR m.status='replied')
      AND NOT EXISTS (SELECT 1 FROM worker_runs n WHERE n.attempt_id=r.attempt_id
                      AND n.generation>r.generation)
) AND NOT EXISTS (
    SELECT 1 FROM worker_native_timeout_recoveries t
    JOIN worker_native_dispatches d USING(operation_id)
    JOIN worker_runs r USING(attempt_id,operation_id,generation)
    WHERE t.operation_id=NEW.operation_id AND d.attempt_id=NEW.attempt_id
      AND d.generation=NEW.generation AND d.adapter IN ('pi','codex','mistral-vibe') AND d.previous_operation IS NULL
      AND t.clean_oid=NEW.clean_oid AND r.error_code='runtime_timeout'
      AND r.reaped=1 AND r.dispatch='dispatched' AND r.process_group IS NOT NULL
      AND NOT EXISTS(SELECT 1 FROM worker_chat_attempts a WHERE a.attempt_id=NEW.attempt_id)
      AND NOT EXISTS(SELECT 1 FROM worker_runs n WHERE n.attempt_id=r.attempt_id
                    AND n.generation>r.generation)
)
BEGIN SELECT RAISE(ABORT,'invalid native boundary'); END;
