SELECT EXISTS(SELECT 1 FROM sqlite_schema
              WHERE type = 'table' AND name = 'worker_activity_tools') AS installed
