WITH candidates AS (
    SELECT w.attempt_id,w.project_id,w.slice_id,w.base_commit,w.branch,w.directory_id,w.path
      FROM lifecycle_current_workers c
      JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
     WHERE c.build_id=:build_id
    UNION ALL
    SELECT a.attempt_id,a.project_id,a.slice_id,a.base_commit,a.branch,a.directory_id,a.path
      FROM slice_attempts a
     WHERE a.build_id=:build_id AND a.state='prepared'
       AND NOT EXISTS (SELECT 1 FROM lifecycle_current_workers c
                        WHERE c.build_id=a.build_id AND c.slice_id=a.slice_id)
), declarations AS (
    SELECT entry.value FROM slice_generations g, json_each(g.graph,'$.slices') entry
     WHERE g.build_id=:build_id
    UNION ALL
    SELECT entry.value FROM lifecycle_rework r, json_each(r.graph_json) entry
     WHERE r.build_id=:build_id
    UNION ALL
    SELECT entry.value FROM toolkit_slice_changes t, json_each(t.replacements) entry
     WHERE t.build_id=:build_id AND t.action='split'
)
SELECT c.attempt_id,c.project_id,
       CAST(coalesce((SELECT json_extract(value,'$.title') FROM declarations
                  WHERE json_extract(value,'$.id')=c.slice_id LIMIT 1),c.slice_id) AS TEXT) AS title,
       c.base_commit,c.branch,c.directory_id,c.path
  FROM candidates c
 WHERE NOT EXISTS (SELECT 1 FROM lifecycle_integrations i
                    WHERE i.build_id=:build_id AND i.attempt_id=c.attempt_id)
 ORDER BY c.project_id,c.slice_id,c.attempt_id LIMIT :limit
