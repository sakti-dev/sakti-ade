SELECT position, prior_state, delivery
FROM captain_attempts
WHERE logical_id = :request_id AND position IS NOT NULL
