UPDATE conversation_tool_calls SET failed = :failed, duration_ms = :duration_ms::nullable(integer),
    detail_preview = coalesce(:detail_preview::nullable(text), detail_preview), pending_approval = NULL
WHERE scope = :scope AND turn_id = :turn_id AND ordinal = :ordinal
  AND failed IS NULL AND ended_ms IS NULL
