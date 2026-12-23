UPDATE captain_attempts
SET proof = :proof
WHERE logical_id = :request_id AND position IS NOT NULL
