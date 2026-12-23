SELECT EXISTS (
    SELECT 1 FROM agents_ranking WHERE agent_id = :agent_id AND pinned = 1
) AS pinned
