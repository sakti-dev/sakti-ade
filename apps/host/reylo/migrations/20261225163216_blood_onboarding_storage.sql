CREATE TABLE blood_onboarding (
    mission_id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT UNIQUE NOT NULL REFERENCES projects(project_id),
    session_json TEXT NOT NULL CHECK(json_valid(session_json)),
    review_json TEXT CHECK(review_json IS NULL OR json_valid(review_json)),
    confirmed INTEGER NOT NULL DEFAULT 0 CHECK(confirmed IN (0, 1))
) STRICT;
CREATE TABLE blood_onboarding_managed (
    mission_id TEXT PRIMARY KEY NOT NULL REFERENCES blood_onboarding(mission_id),
    draft_json TEXT CHECK(draft_json IS NULL OR json_valid(draft_json)),
    completion_json TEXT CHECK(completion_json IS NULL OR json_valid(completion_json)),
    phase TEXT NOT NULL DEFAULT 'discussing'
        CHECK(phase IN ('running','discussing','ready','failed','done','cancelled'))
) STRICT;
