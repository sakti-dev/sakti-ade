-- Run inside the integration owner's 2 -> 3 migration, under the Host lock.
CREATE TABLE agents_profiles (
    sequence INTEGER PRIMARY KEY,
    profile_id TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    configuration TEXT NOT NULL
);
CREATE TABLE agents_preferences (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    revision INTEGER NOT NULL CHECK (revision BETWEEN 0 AND 4294967295),
    default_selection TEXT
);
INSERT INTO agents_preferences(singleton, revision) VALUES (1, 0);
CREATE TABLE agents_ranking (
    agent_id TEXT PRIMARY KEY NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    explicit_selections INTEGER NOT NULL DEFAULT 0 CHECK (explicit_selections BETWEEN 0 AND 4294967295)
);
CREATE TABLE agents_operations (
    request_id TEXT PRIMARY KEY NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('profile', 'preferences', 'selection')),
    payload TEXT NOT NULL,
    profile_id TEXT REFERENCES agents_profiles(profile_id),
    CHECK ((action = 'profile') = (profile_id IS NOT NULL))
);
