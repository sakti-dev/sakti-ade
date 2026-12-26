CREATE TABLE blood_skill_deliveries (
    mission_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    generation_key TEXT NOT NULL,
    generation INTEGER NOT NULL,
    role TEXT NOT NULL CHECK(role IN ('plan','specify','worker','verify')),
    project_ids TEXT NOT NULL CHECK(json_valid(project_ids)),
    allow_script_control INTEGER NOT NULL CHECK(allow_script_control IN (0,1)),
    allow_skills INTEGER NOT NULL CHECK(allow_skills IN (0,1)),
    PRIMARY KEY (mission_id, attempt_id, generation_key)
);
CREATE TABLE blood_skill_delivery_items (
    mission_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    generation_key TEXT NOT NULL,
    position INTEGER NOT NULL,
    skill_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision > 0),
    payload TEXT NOT NULL CHECK(json_valid(payload)),
    PRIMARY KEY (mission_id, attempt_id, generation_key, position),
    UNIQUE (mission_id, attempt_id, generation_key, skill_id),
    FOREIGN KEY (mission_id, attempt_id, generation_key)
        REFERENCES blood_skill_deliveries(mission_id, attempt_id, generation_key)
);
CREATE TABLE blood_skill_delivery_receipts (
    mission_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    generation_key TEXT NOT NULL,
    generation INTEGER NOT NULL CHECK(generation >= 0),
    skill_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision > 0),
    PRIMARY KEY (mission_id, attempt_id, generation_key, skill_id)
);
CREATE TABLE blood_skill_operations (
    request_id TEXT PRIMARY KEY NOT NULL CHECK(length(request_id) = 36),
    action TEXT NOT NULL CHECK(action IN ('publish', 'set_enabled')),
    payload TEXT NOT NULL,
    skill_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision >= 1),
    enabled INTEGER NOT NULL CHECK(enabled IN (0, 1))
) STRICT;
CREATE TABLE blood_skill_registry (
    skill_id TEXT PRIMARY KEY NOT NULL CHECK(length(skill_id) = 36),
    revision INTEGER NOT NULL CHECK(revision >= 1),
    enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0, 1))
) STRICT;
CREATE TABLE blood_skill_versions (
    skill_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision >= 1),
    name TEXT NOT NULL CHECK(length(name) > 0 AND length(CAST(name AS BLOB)) <= 128),
    description TEXT NOT NULL CHECK(length(CAST(description AS BLOB)) <= 1024),
    markdown TEXT NOT NULL CHECK(length(CAST(markdown AS BLOB)) <= 32768),
    roles_json TEXT NOT NULL CHECK(json_valid(roles_json)),
    project_ids_json TEXT NOT NULL CHECK(json_valid(project_ids_json)),
    PRIMARY KEY(skill_id, revision),
    FOREIGN KEY(skill_id) REFERENCES blood_skill_registry(skill_id)
) STRICT;
