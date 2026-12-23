SELECT 1 AS present
FROM lifecycle_worker_attempts
WHERE attempt_id = :attempt_id
LIMIT 1
