-- One intent, including its stable runtime operation ID, precedes any Leader dispatch.
-- The accepted JSON is a single ordered document. Never publish a graph prefix.
CREATE TABLE slice_generations (
    build_id TEXT PRIMARY KEY NOT NULL REFERENCES build_authorizations(build_id),
    operation_id TEXT UNIQUE NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('planning','ready','failed','interrupted')),
    error_code TEXT,
    graph TEXT,
    CHECK ((state='ready') = (graph IS NOT NULL)),
    CHECK ((state IN ('failed','interrupted')) = (error_code IS NOT NULL)),
    CHECK (error_code IS NULL OR
           (state='failed' AND error_code IN ('graph_invalid','planning_failed','project_unavailable')) OR
           (state='interrupted' AND error_code='host_interrupted'))
);
CREATE TRIGGER slice_terminal BEFORE UPDATE ON slice_generations
WHEN OLD.state!='planning' OR NEW.build_id!=OLD.build_id OR NEW.operation_id!=OLD.operation_id
BEGIN SELECT RAISE(ABORT,'terminal generation'); END;

-- Mission creation order is mission_approvals.sequence, not the graph completion order.
CREATE TABLE slice_cursor (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    last_mission TEXT REFERENCES mission_approvals(mission_id)
);
INSERT INTO slice_cursor VALUES(1,NULL);
CREATE TABLE slice_attempts (
    build_id TEXT NOT NULL REFERENCES slice_generations(build_id),
    slice_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL UNIQUE,
    base_commit TEXT NOT NULL CHECK(length(base_commit) IN (40,64)),
    branch TEXT NOT NULL UNIQUE,
    path TEXT NOT NULL UNIQUE,
    directory_id TEXT,
    state TEXT NOT NULL CHECK(state IN ('preparing','prepared','needs_attention')),
    error_code TEXT CHECK(error_code IN ('project_unavailable','preparation_failed','needs_attention')),
    PRIMARY KEY(build_id,slice_id),
    FOREIGN KEY(build_id,project_id) REFERENCES build_members(build_id,project_id),
    CHECK((state='needs_attention') = (error_code IS NOT NULL)),
    CHECK(state!='prepared' OR directory_id IS NOT NULL)
);
