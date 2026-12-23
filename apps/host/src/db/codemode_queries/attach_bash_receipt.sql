UPDATE conversation_tool_calls SET detail_preview = :preview
WHERE scope = :scope AND turn_id = :turn_id AND ordinal = :ordinal
  AND parent_script_id = :script_id AND name = 'bash' AND failed IS NULL AND ended_ms IS NULL
  AND EXISTS (
      SELECT 1 FROM codemode_runs WHERE script_id = :script_id AND scope = :scope
        AND turn_id = :turn_id AND conversation_id = :conversation_id AND status = 'running'
  )
