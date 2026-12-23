SELECT COALESCE(SUM(length(CAST(key AS BLOB)) + length(CAST(value_json AS BLOB))), 0) AS bytes
FROM codemode_store WHERE scope = :scope AND conversation_id = :conversation_id
