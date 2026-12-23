SELECT CAST(json_extract(document, '$.workflow') AS TEXT) AS workflow
FROM project_onboarding
WHERE project_id = :project_id AND json_extract(document, '$.state') = 'done'
