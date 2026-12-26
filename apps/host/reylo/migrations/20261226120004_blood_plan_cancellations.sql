CREATE TABLE blood_plan_cancellations (
    request_id TEXT PRIMARY KEY NOT NULL,
    turn_request_id TEXT NOT NULL REFERENCES plan_turns(request_id),
    created_ms INTEGER NOT NULL
);
