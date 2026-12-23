-- The checkpoint must belong to the newest completed global exchange.
SELECT n.checkpoint, s.selection_json, COALESCE(s.configured, 0) AS configured
FROM plan_native_checkpoints n
LEFT JOIN plan_answer_selections s USING(request_id)
WHERE n.request_id = (
  SELECT t.request_id
  FROM plan_turns t
  WHERE t.status = 'completed'
    AND NOT EXISTS (SELECT 1 FROM explorations e WHERE e.request_id = t.request_id)
  ORDER BY t.sequence DESC
  LIMIT 1
)
