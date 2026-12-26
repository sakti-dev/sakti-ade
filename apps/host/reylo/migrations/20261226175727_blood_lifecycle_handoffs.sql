CREATE TABLE blood_lifecycle_handoffs (
    mission_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    build_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(mission_id, request_id)
);
