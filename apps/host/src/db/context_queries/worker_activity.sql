SELECT CAST(json_object('started_ms', r.started_ms, 'ended_ms', r.ended_ms, 'tools', json((
    SELECT json_group_array(json_object('id', ordinal, 'kind', kind, 'path', path, 'status', status) ORDER BY ordinal)
    FROM worker_activity_tools WHERE operation_id = r.operation_id
))) AS TEXT) AS worker_activity
FROM worker_activity_runs r
WHERE r.operation_id = :operation_id
