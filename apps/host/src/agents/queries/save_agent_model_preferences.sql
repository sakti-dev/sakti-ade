INSERT INTO agent_model_preferences (agent_id, document)
VALUES (:agent_id, :document)
ON CONFLICT(agent_id) DO UPDATE SET document = excluded.document
