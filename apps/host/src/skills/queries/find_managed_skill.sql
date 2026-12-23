SELECT id, source, slug, name, enabled
FROM managed_skills
WHERE source = :source AND slug = :slug
