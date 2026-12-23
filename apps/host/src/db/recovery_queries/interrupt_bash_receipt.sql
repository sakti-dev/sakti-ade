UPDATE codemode_bash_output
SET state = 'interrupted', exit_code = NULL, truncated = 1,
    total_bytes = :total_bytes, ended_ms = MAX(started_ms, :ended_ms)
WHERE id = :id AND state = 'writing'
