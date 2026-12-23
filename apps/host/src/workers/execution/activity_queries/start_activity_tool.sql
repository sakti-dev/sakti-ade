INSERT OR IGNORE INTO worker_activity_tools(operation_id, ordinal, kind, path, status)
SELECT a.operation_id, :ordinal::integer, :kind::text, :path::nullable(text), 'running'
FROM worker_activity_runs a JOIN worker_runs r USING(operation_id)
WHERE r.operation_id = :operation_id AND r.dispatch = 'dispatched' AND r.reaped = 0
  AND a.ended_ms IS NULL
