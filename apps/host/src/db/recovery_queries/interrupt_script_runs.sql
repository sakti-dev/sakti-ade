UPDATE codemode_runs
SET status = 'interrupted', ended_ms = MAX(started_ms, :ended_ms), paused_line = NULL
WHERE status = 'running'
