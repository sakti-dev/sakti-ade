SELECT notification_id, project_id, project_name, root_path, branch, commit_oid,
       summary, captain_handoff, changed_files_json, scripts_json, workflow_skills_json, created_ms
FROM project_onboarding_notifications
WHERE delivered_ms IS NULL
ORDER BY created_ms, notification_id
