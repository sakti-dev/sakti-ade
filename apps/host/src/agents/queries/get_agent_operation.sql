SELECT action, payload, profile_id
FROM agents_operations
WHERE request_id = :request_id
