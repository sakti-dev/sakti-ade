SELECT CAST(json_object(
    'purpose', purpose, 'captured_ms', captured_ms, 'selection', json(selection),
    'effective_model', effective_model, 'host_instructions', instructions,
    'adapter_input', json(input), 'usage', json(usage),
    'instruction_delivery', d.instruction_delivery,
    'instruction_refresh_reason', d.instruction_refresh_reason,
    'session_transition', d.session_transition
) AS TEXT) AS prepared_input
FROM conversation_context_inputs i
LEFT JOIN conversation_context_delivery d ON d.input_ordinal = i.ordinal
WHERE i.operation_id = :operation_id
ORDER BY i.ordinal DESC
LIMIT 1
