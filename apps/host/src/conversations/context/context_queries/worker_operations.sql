SELECT operation_id, generation
FROM worker_runs
WHERE attempt_id = :attempt_id AND generation > :after
ORDER BY generation
LIMIT :limit::integer
