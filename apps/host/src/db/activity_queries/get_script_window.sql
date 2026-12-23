SELECT MIN(started_ms) AS started_ms,
       CASE WHEN COUNT(ended_ms) = COUNT(*) THEN MAX(ended_ms) END AS ended_ms
FROM codemode_runs
WHERE scope = :scope AND turn_id = :turn_id
