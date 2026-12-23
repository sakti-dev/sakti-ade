INSERT INTO agents_ranking (agent_id, explicit_selections)
VALUES (:agent_id, 1)
ON CONFLICT(agent_id) DO UPDATE SET explicit_selections = min(explicit_selections + 1, 4294967295)
