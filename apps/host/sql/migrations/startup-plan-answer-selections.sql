-- Accepted Plan work has exactly one immutable selection; pre-upgrade turns
-- keep their legacy path. No login state or credentials in this snapshot.
CREATE TABLE IF NOT EXISTS plan_answer_selections (
    request_id TEXT PRIMARY KEY NOT NULL REFERENCES plan_turns(request_id),
    selection_json TEXT NOT NULL CHECK(json_valid(selection_json) AND json_type(selection_json)='object'),
    configured INTEGER NOT NULL CHECK(configured IN (0,1))
);
