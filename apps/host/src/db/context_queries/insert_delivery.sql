INSERT INTO conversation_context_delivery
    (input_ordinal, instruction_delivery, instruction_refresh_reason, session_transition)
VALUES (:input_ordinal, :instruction_delivery, :instruction_refresh_reason::nullable(text), :session_transition)
