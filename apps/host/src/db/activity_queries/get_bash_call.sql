SELECT detail_preview, project, path FROM conversation_tool_calls
WHERE scope = :scope AND turn_id = :turn_id AND ordinal = :ordinal AND parent_script_id = :script_id
