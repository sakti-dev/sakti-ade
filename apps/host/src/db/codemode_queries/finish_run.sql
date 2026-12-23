UPDATE codemode_runs
SET status = :status, console_output = :console_output, return_preview = :return_preview,
    error_message = :error_message, error_line = :error_line, overflow_artifact_id = :overflow_artifact_id,
    ended_ms = MAX(started_ms, :ended_ms::integer), paused_line = NULL
WHERE script_id = :script_id AND status = 'running'
