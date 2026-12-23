INSERT INTO codemode_store(scope, conversation_id, key, value_json, updated_ms)
VALUES (:scope, :conversation_id, :key, :value_json, :updated_ms)
ON CONFLICT(scope, conversation_id, key) DO UPDATE
SET value_json = excluded.value_json, updated_ms = excluded.updated_ms
