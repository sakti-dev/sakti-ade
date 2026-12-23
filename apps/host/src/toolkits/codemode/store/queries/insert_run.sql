INSERT INTO codemode_runs(script_id, scope, conversation_id, turn_id, ordinal, code, line_count, status, started_ms)
VALUES (:script_id, :scope, :conversation_id, :turn_id, :ordinal, :code, :line_count, 'running', :started_ms)
