INSERT INTO agents_ranking (agent_id, pinned)
VALUES (:agent_id, 1)
ON CONFLICT(agent_id) DO UPDATE SET pinned = 1
