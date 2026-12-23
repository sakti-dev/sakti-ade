SELECT p.project_id, CAST(COALESCE(json_extract(p.project_json, '$.name'), p.project_id) AS TEXT) AS name,
       m.state, m.base_commit, m.branch, m.location, m.directory_id, m.path, m.error
FROM mission_members p
LEFT JOIN mission_delivery_gate g USING(mission_id)
LEFT JOIN build_members m ON m.build_id = g.build_id AND m.project_id = p.project_id
WHERE p.mission_id = :mission_id
  AND (:project_id::nullable(text) IS NULL OR p.project_id = :project_id::nullable(text))
ORDER BY p.ordinal
