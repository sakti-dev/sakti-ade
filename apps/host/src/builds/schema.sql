-- Applied once by the integrator after the shared delivery gate and Specify schema.
CREATE TABLE build_authorizations (
    build_id TEXT PRIMARY KEY NOT NULL,
    mission_id TEXT NOT NULL UNIQUE REFERENCES mission_delivery_gate(mission_id),
    revision INTEGER NOT NULL CHECK (revision BETWEEN 1 AND 4294967295),
    specification TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('preparing','ready','failed','interrupted')),
    error TEXT,
    CHECK ((state IN ('failed','interrupted')) = (error IS NOT NULL))
);
CREATE INDEX build_pending ON build_authorizations(state);
CREATE TABLE build_members (
    build_id TEXT NOT NULL REFERENCES build_authorizations(build_id),
    project_id TEXT NOT NULL,
    base_branch TEXT NOT NULL,
    base_commit TEXT NOT NULL,
    branch TEXT NOT NULL,
    location TEXT NOT NULL,
    directory_id TEXT,
    projection_id TEXT,
    path TEXT,
    state TEXT NOT NULL CHECK (state IN ('pending','creating','ready','failed','needs_attention')),
    error TEXT,
    CHECK ((state IN ('failed','needs_attention')) = (error IS NOT NULL)),
    CHECK (state != 'ready' OR (directory_id IS NOT NULL AND projection_id IS NOT NULL AND path IS NOT NULL)),
    PRIMARY KEY (build_id,project_id)
);
CREATE TABLE build_operations (
    request_id TEXT PRIMARY KEY NOT NULL,
    build_id TEXT NOT NULL REFERENCES build_authorizations(build_id),
    kind TEXT NOT NULL CHECK (kind IN ('approve','retry')),
    payload TEXT NOT NULL
);
