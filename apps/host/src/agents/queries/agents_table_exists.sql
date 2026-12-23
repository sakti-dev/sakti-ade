SELECT EXISTS (
    SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = :name::text
) AS installed
