UPDATE agents_preferences
SET revision = revision + 1
WHERE singleton = 1 AND revision < 4294967295
