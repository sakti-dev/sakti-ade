-- Additive under the existing locked Services startup transaction.
-- Absence is a legacy/default selection; no write rewrites an accepted turn.
CREATE TABLE IF NOT EXISTS agent_role_preferences (
    role TEXT PRIMARY KEY NOT NULL CHECK(role IN ('plan','verify')),
    selection_json TEXT NOT NULL CHECK(json_valid(selection_json) AND json_type(selection_json)='object')
);
CREATE TABLE IF NOT EXISTS verify_reviewer_bindings (
    run_id TEXT PRIMARY KEY NOT NULL REFERENCES verify_runs(run_id),
    selection_json TEXT NOT NULL CHECK(json_valid(selection_json) AND json_type(selection_json)='object')
);
