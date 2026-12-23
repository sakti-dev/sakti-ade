UPDATE conversation_context_tools
SET ended_ms = :ended_ms, result = :result::nullable(text), status = :status
WHERE ordinal = :ordinal AND status = 'running'
