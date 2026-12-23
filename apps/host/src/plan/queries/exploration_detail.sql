SELECT exploration_id, request_id, status, findings_text, error_code, error_project_id,
       EXISTS (
         SELECT 1 FROM plan_index_failures f WHERE f.request_id = e.request_id
       ) AS index_unavailable
FROM explorations e
WHERE exploration_id = :exploration_id
