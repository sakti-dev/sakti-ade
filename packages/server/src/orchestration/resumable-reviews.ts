/**
 * The turn whose explicit resume can deliver a verdict for the current Mission.
 * Older clients finished the continuation as ordinary chat, so its successful
 * chat status alone is not proof that the review lifecycle finished.
 */
export const RESUMABLE_REVIEWS_SQL = `
  SELECT t.workspace_id, t.id AS turn_id, r.id AS run_id, original.user_text AS prompt
  FROM orchestration_runs r
  JOIN workspaces w ON w.id = r.mission_workspace_id
  JOIN orchestration_review_handoffs h ON h.run_id = r.id
  JOIN turns original ON original.id = 'review:' || r.id AND original.workspace_id = w.id
  JOIN turns t ON t.workspace_id = w.id AND t.seq = (
    SELECT MAX(seq) FROM turns WHERE workspace_id = w.id
  )
  WHERE w.kind = 'mission' AND w.phase = 'verify' AND w.status = 'in_progress'
    AND r.status = 'completed' AND h.state IN ('accepted','failed')
    AND r.id = (SELECT id FROM orchestration_runs WHERE mission_workspace_id = w.id
                ORDER BY created_at DESC, rowid DESC LIMIT 1)
    AND ((t.status = 'interrupted' AND (t.id = original.id OR t.id GLOB original.id || ':*'))
      OR (h.state = 'failed' AND original.status = 'interrupted'
          AND t.status IN ('completed','interrupted') AND t.seq > original.seq
          AND t.user_text = 'The previous turn was interrupted by an application restart before it completed. Continue the original request from where it stopped without repeating completed work. Original request: ' || substr(original.user_text, 1, 500)))
`;
