SELECT project_id, name, commit_id
FROM exploration_projects
WHERE exploration_id = :exploration_id
ORDER BY project_id
