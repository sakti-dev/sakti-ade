SELECT t.ordinal, CAST(json_object(
    'id', t.ordinal, 'name', t.tool, 'started_ms', t.started_ms,
    'ended_ms', t.ended_ms, 'status', t.status,
    'arguments', json(t.arguments), 'result', json(t.result)
) AS TEXT) AS tool
FROM conversation_context_inputs i
JOIN conversation_context_tools t ON t.input_ordinal = i.ordinal
WHERE i.operation_id = :operation_id AND t.ordinal > :after
ORDER BY t.ordinal
LIMIT :limit::integer
