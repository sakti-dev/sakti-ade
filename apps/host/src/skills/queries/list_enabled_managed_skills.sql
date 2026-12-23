SELECT id, source, slug, name
FROM managed_skills
WHERE enabled = 1
ORDER BY source, slug, id
