INSERT INTO project_onboarding_notifications (
    notification_id, project_id, project_name, root_path, branch, commit_oid,
    summary, captain_handoff, changed_files_json, scripts_json, workflow_skills_json, created_ms
) VALUES (
    :notification_id, :project_id, :project_name, :root_path, :branch, :commit_oid,
    :summary, :captain_handoff, :changed_files_json, :scripts_json, :workflow_skills_json, :created_ms
)
