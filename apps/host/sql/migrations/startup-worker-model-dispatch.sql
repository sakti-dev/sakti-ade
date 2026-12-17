-- Extend the native continuity guard for explicit, journaled model and runtime changes.
DROP TRIGGER IF EXISTS worker_native_dispatch_guard;
CREATE TRIGGER worker_native_dispatch_guard BEFORE INSERT ON worker_native_dispatches
WHEN NOT EXISTS (
    SELECT 1 FROM worker_runs r
    WHERE r.attempt_id=NEW.attempt_id AND r.operation_id=NEW.operation_id
      AND r.generation=NEW.generation AND r.dispatch='dispatched'
      AND r.process_group IS NOT NULL AND r.reaped=0 AND r.error_code IS NULL
) OR (NEW.previous_operation IS NULL AND EXISTS (
    SELECT 1 FROM worker_native_dispatches WHERE attempt_id=NEW.attempt_id
) AND NOT EXISTS (
    SELECT 1 FROM worker_operation_models target
    JOIN worker_native_dispatches source ON source.attempt_id=NEW.attempt_id
    LEFT JOIN worker_native_boundaries b ON b.operation_id=source.operation_id
    LEFT JOIN worker_stop_boundaries stopped ON stopped.operation_id=source.operation_id
    JOIN worker_runs r ON r.operation_id=source.operation_id
    JOIN worker_chat_attempts a ON a.attempt_id=NEW.attempt_id
    JOIN worker_chat_messages m ON m.operation_id=NEW.operation_id AND m.attempt_id=a.attempt_id
    WHERE target.operation_id=NEW.operation_id AND target.session_epoch=NEW.operation_id
      AND json_extract(target.selection,'$.configuration.agent_id')=NEW.adapter
      AND json_extract(target.previous,'$.configuration.agent_id')=source.adapter
      AND source.generation<NEW.generation AND r.reaped=1 AND r.dispatch='dispatched'
      AND ((source.adapter!=NEW.adapter AND r.error_code IS NULL AND b.clean_oid=a.clean_oid)
        OR (r.error_code='user_cancelled' AND stopped.clean_oid=a.clean_oid))
      AND m.status='dispatching'
      AND NOT EXISTS (SELECT 1 FROM worker_native_dispatches n
                      WHERE n.attempt_id=source.attempt_id AND n.generation>source.generation)
)) OR (NEW.previous_operation IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM worker_native_boundaries b JOIN worker_native_dispatches d USING(operation_id)
    JOIN worker_chat_messages m ON m.attempt_id=b.attempt_id
    WHERE b.attempt_id=NEW.attempt_id AND b.operation_id=NEW.previous_operation
      AND m.operation_id=NEW.operation_id AND m.status='dispatching'
      AND b.generation<NEW.generation AND d.adapter=NEW.adapter
      AND (d.fingerprint=NEW.fingerprint OR (
        NEW.origin='native_resume' AND EXISTS (
          SELECT 1 FROM worker_operation_models target
          JOIN worker_control k ON k.attempt_id=NEW.attempt_id
          LEFT JOIN worker_operation_models source ON source.operation_id=d.operation_id
          WHERE target.operation_id=NEW.operation_id
            AND target.selection!=target.previous
            AND target.previous=coalesce(source.selection,k.selection_json)
            AND target.session_epoch IS source.session_epoch
        )))
      AND NOT EXISTS (SELECT 1 FROM worker_native_dispatches n
                      WHERE n.attempt_id=b.attempt_id AND n.generation>b.generation)
      AND ((NEW.origin='native_resume' AND NEW.native_id=d.native_id AND NOT EXISTS
               (SELECT 1 FROM worker_native_missing WHERE previous_operation=b.operation_id))
        OR (NEW.origin='transcript_rebuild' AND NEW.native_id!=d.native_id AND EXISTS
               (SELECT 1 FROM worker_native_missing WHERE previous_operation=b.operation_id
                AND attempt_id=NEW.attempt_id AND operation_id=NEW.operation_id AND generation=NEW.generation)))
))
BEGIN SELECT RAISE(ABORT,'invalid native dispatch'); END;
