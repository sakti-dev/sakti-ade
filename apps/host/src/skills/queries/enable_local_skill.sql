INSERT INTO local_skill_enablement (id)
VALUES (:id)
ON CONFLICT(id) DO NOTHING
