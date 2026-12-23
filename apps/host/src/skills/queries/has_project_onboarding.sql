SELECT EXISTS (
    SELECT 1
    FROM sqlite_schema
    WHERE name = 'project_onboarding' AND type = 'table'
) AS present
