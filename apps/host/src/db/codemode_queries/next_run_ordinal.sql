SELECT COALESCE(MAX(ordinal), 0) + 1 AS ordinal
FROM codemode_runs WHERE scope = :scope AND turn_id = :turn_id
