CREATE TABLE IF NOT EXISTS mission_preparations (
            request_id TEXT PRIMARY KEY REFERENCES plan_turns(request_id),
            state TEXT NOT NULL CHECK(state IN ('skipped','running','done','failed'))
        );
