SELECT project_id, name, root_path
FROM projects
WHERE common_dir = :common_dir
