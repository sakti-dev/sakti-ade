SELECT key, value_json FROM codemode_store
WHERE scope = :scope AND conversation_id = :conversation_id
