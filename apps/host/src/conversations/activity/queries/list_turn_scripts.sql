SELECT script_id, line_count, status, ended_ms - started_ms AS duration_ms,
       code, console_output, return_preview, error_message, error_line, paused_line, overflow_artifact_id
FROM codemode_runs
WHERE scope = :scope AND turn_id = :turn_id
ORDER BY ordinal, script_id
