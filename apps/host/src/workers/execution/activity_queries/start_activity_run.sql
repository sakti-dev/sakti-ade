INSERT OR IGNORE INTO worker_activity_runs(operation_id, started_ms)
SELECT operation_id, :started_ms::integer FROM worker_runs
WHERE operation_id = :operation_id AND dispatch = 'dispatched' AND reaped = 0
