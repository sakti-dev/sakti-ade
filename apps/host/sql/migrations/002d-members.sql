INSERT INTO exploration_projects(exploration_id, project_id, name, commit_id)
SELECT ?1, project_id, name, commit_id FROM plan_turn_projects WHERE request_id=?2;
