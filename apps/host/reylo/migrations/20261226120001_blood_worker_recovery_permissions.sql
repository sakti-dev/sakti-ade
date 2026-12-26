CREATE TABLE blood_multi_permission_modes (
    sequence INTEGER PRIMARY KEY,
    mission_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    mode TEXT NOT NULL CHECK(mode IN ('ask_for_approval','accept_edits','full_access')),
    created_ms INTEGER NOT NULL,
    UNIQUE(mission_id, request_id)
);
CREATE TABLE blood_multi_repair_commands (
    request_id TEXT PRIMARY KEY NOT NULL,
    mission_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    review_id TEXT NOT NULL,
    request_json TEXT NOT NULL,
    created_ms INTEGER NOT NULL
);
CREATE TABLE blood_multi_worker_commands (
    mission_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    command TEXT NOT NULL CHECK(command IN ('pause','resume','cancel','retry')),
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(mission_id, request_id)
);
CREATE TABLE blood_multi_worker_control (
    attempt_id TEXT PRIMARY KEY NOT NULL,
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    mission_id TEXT NOT NULL,
    intent TEXT CHECK(intent IN ('pause','cancel','resume','retry')),
    generation INTEGER NOT NULL DEFAULT 0 CHECK(generation >= 0),
    requeued INTEGER NOT NULL DEFAULT 0 CHECK(requeued IN (0,1)),
    updated_ms INTEGER NOT NULL
);
CREATE TABLE blood_worker_permission_answers (
    mission_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    permission_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    decision TEXT NOT NULL CHECK(decision IN ('allow','deny')),
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(mission_id, request_id)
);
CREATE TABLE blood_worker_permissions (
    sequence INTEGER PRIMARY KEY,
    permission_id TEXT NOT NULL UNIQUE,
    mission_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    generation INTEGER NOT NULL CHECK(generation >= 0),
    project_id TEXT NOT NULL,
    mode TEXT NOT NULL CHECK(mode IN ('ask_for_approval','accept_edits','full_access')),
    tool TEXT NOT NULL,
    path TEXT NOT NULL,
    args_json TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending'
        CHECK(status IN ('pending','allowed','denied','consumed')),
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL
);
create index blood_multi_permission_modes_by_mission
    ON blood_multi_permission_modes(mission_id, sequence);
create index blood_worker_permissions_by_attempt
    ON blood_worker_permissions(mission_id, attempt_id, sequence);
