SELECT p.project_id, CAST(coalesce(json_extract(p.project_json,'$.name'),p.project_id) AS TEXT) AS name,
      m.state, m.base_commit, m.branch, m.directory_id, m.path, m.location
 FROM mission_members p
  LEFT JOIN build_members m ON m.build_id=:build_id::nullable(text) AND m.project_id=p.project_id
WHERE p.mission_id=:mission_id ORDER BY p.ordinal
