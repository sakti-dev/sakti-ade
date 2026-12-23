SELECT name, root_path, common_dir
FROM projects
WHERE project_id = :project_id
