UPDATE conversation_tool_calls SET failed = :failed
WHERE scope = :scope AND turn_id = :turn_id AND ordinal = :ordinal
  AND failed IS NULL AND ended_ms IS NULL
