UPDATE conversation_tool_calls SET project = :project, path = :path
WHERE scope = :scope AND turn_id = :turn_id AND ordinal = :ordinal AND parent_script_id = :script_id
  AND name = 'bash' AND failed IS NULL AND ended_ms IS NULL
