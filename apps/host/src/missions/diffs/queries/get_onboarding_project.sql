SELECT m.project_id, p.name FROM onboarding_missions m
JOIN projects p USING(project_id) WHERE m.mission_id=:mission_id
