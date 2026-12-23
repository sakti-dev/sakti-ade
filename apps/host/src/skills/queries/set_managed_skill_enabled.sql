UPDATE managed_skills
SET enabled = :enabled
WHERE id = :id
RETURNING id, source, slug, name, enabled
