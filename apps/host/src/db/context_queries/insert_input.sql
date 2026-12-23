INSERT INTO conversation_context_inputs
    (operation_id, purpose, captured_ms, selection, effective_model, instructions, input)
VALUES (
    :operation_id, :purpose, :captured_ms, :selection,
    :effective_model::nullable(text), :instructions::nullable(text), :input::nullable(text)
)
RETURNING ordinal
