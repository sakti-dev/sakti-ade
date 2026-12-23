-- Reuse the recorded Project scope of each exchange when available.
WITH visible AS (
  SELECT project_id
  FROM projects p
  WHERE NOT EXISTS (
    SELECT 1 FROM explorations WHERE request_id = :current_id
  ) OR EXISTS (
    SELECT 1
    FROM exploration_projects x JOIN explorations e USING(exploration_id)
    WHERE e.request_id = :current_id AND x.project_id = p.project_id
  )
)
SELECT t.user_text, t.assistant_text
FROM plan_turns t
LEFT JOIN captain_attempts a ON a.logical_id = t.request_id
WHERE t.status = 'completed' AND (
  (a.position IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM json_each(a.project_ids)
    WHERE value NOT IN (SELECT project_id FROM visible)
  )) OR (a.position IS NULL AND (
    NOT EXISTS (SELECT 1 FROM explorations WHERE request_id = :current_id)
    OR (EXISTS (SELECT 1 FROM explorations WHERE request_id = t.request_id) AND NOT EXISTS (
      SELECT 1
      FROM explorations e JOIN exploration_projects x USING(exploration_id)
      WHERE e.request_id = t.request_id AND x.project_id NOT IN (SELECT project_id FROM visible)
    ))
  ))
)
ORDER BY t.sequence DESC
