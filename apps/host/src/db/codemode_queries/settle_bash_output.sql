UPDATE codemode_bash_output
SET state = :state, exit_code = :exit_code, total_bytes = :total_bytes,
    truncated = :truncated, ended_ms = MAX(started_ms, :ended_ms::integer)
WHERE id = :id AND state = 'writing'
