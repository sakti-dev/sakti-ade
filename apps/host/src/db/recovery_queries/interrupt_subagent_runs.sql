UPDATE subagent_runs
SET status = 'interrupted', ended_ms = MAX(started_ms, :ended_ms)
WHERE status = 'running'
