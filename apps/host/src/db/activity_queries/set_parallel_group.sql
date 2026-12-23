UPDATE conversation_tool_calls SET parallel_group = :parallel_group
WHERE scope = :scope AND turn_id = :turn_id AND ordinal = :ordinal AND parent_script_id = :script_id
