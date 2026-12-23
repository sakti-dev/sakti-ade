SELECT m.project_id, p.common_dir,
      CAST(json_extract(o.document,'$.state') AS TEXT) AS state,
      CAST(json_extract(o.document,'$.base_commit') AS TEXT) AS base_commit,
      CAST(json_extract(o.document,'$.worktree_path') AS TEXT) AS path,
      CAST(json_extract(o.document,'$.worktree_identity[0]') AS INTEGER) AS device,
      CAST(json_extract(o.document,'$.worktree_identity[1]') AS INTEGER) AS inode
 FROM onboarding_missions m
 LEFT JOIN projects p USING(project_id)
 LEFT JOIN project_onboarding o USING(project_id)
WHERE m.mission_id=:mission_id
