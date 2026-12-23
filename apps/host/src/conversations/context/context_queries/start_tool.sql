INSERT INTO conversation_context_tools
    (input_ordinal, tool, started_ms, arguments, status)
SELECT ordinal, :tool::text, :started_ms::integer, :arguments::nullable(text), 'running'
FROM conversation_context_inputs
WHERE operation_id = :operation_id
ORDER BY ordinal DESC
LIMIT 1
RETURNING ordinal
