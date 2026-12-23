SELECT agent_id, pinned, explicit_selections
FROM agents_ranking
WHERE pinned = 1 OR explicit_selections > 0
ORDER BY pinned DESC, explicit_selections DESC, agent_id ASC
