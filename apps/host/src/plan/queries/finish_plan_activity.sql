UPDATE conversation_tool_calls
SET ended_ms = MAX(started_ms, :ended_ms)
WHERE scope = 'plan' AND turn_id = :turn_id AND ended_ms IS NULL
