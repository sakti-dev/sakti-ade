UPDATE exploration_projects
SET commit_id = :commit_id
WHERE project_id = :project_id
  AND (
    commit_id IS NULL
    OR (commit_id = :commit_id AND EXISTS (
      SELECT 1 FROM captain_attempts
      WHERE logical_id = :request_id AND prior_proof IS NOT NULL
    ))
  )
  AND exploration_id = (
    SELECT exploration_id FROM explorations
    WHERE request_id = :request_id AND status = 'running'
  )
