SELECT project_id,slice_id,base_commit,branch,directory_id,path
  FROM lifecycle_worker_attempts WHERE build_id=:build_id AND attempt_id=:attempt_id
 UNION ALL
SELECT project_id,slice_id,base_commit,branch,directory_id,path
  FROM slice_attempts WHERE build_id=:build_id AND attempt_id=:attempt_id AND state='prepared'
 LIMIT 1
