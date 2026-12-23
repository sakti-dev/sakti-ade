UPDATE conversation_context_inputs SET usage = :usage
WHERE ordinal = (
    SELECT max(ordinal) FROM conversation_context_inputs WHERE operation_id = :operation_id
)
