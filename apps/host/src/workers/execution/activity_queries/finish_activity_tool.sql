UPDATE worker_activity_tools SET status = :status
WHERE operation_id = :operation_id AND ordinal = :ordinal AND status = 'running'
  AND EXISTS (
      SELECT 1 FROM worker_runs r JOIN worker_activity_runs a USING(operation_id)
      WHERE r.operation_id = :operation_id AND r.reaped = 0
        AND r.dispatch = 'dispatched' AND a.ended_ms IS NULL
  )
