CREATE TABLE blood_script_run_leases (
    scope_key TEXT NOT NULL,
    script_id TEXT NOT NULL,
    operation TEXT NOT NULL,
    run_id TEXT,
    PRIMARY KEY (scope_key, script_id)
);
CREATE TABLE blood_script_runs (
    scope_key TEXT NOT NULL,
    script_id TEXT NOT NULL,
    name TEXT NOT NULL,
    command TEXT NOT NULL,
    run_id TEXT NOT NULL UNIQUE,
    state TEXT NOT NULL CHECK(state IN
        ('running','finished','failed','stopped','interrupted','cleanup_failed')),
    exit_code INTEGER,
    output TEXT NOT NULL DEFAULT ''
        CHECK(length(CAST(output AS BLOB)) <= 24576),
    PRIMARY KEY (scope_key, script_id)
);
