-- Integration-owned schema boundary. Applied after schema4, before the two service schemas.
CREATE TABLE mission_delivery_gate (
 mission_id TEXT PRIMARY KEY NOT NULL REFERENCES mission_approvals(mission_id),
 spec_revision INTEGER NOT NULL CHECK(spec_revision BETWEEN 1 AND 4294967295),
 approved_revision INTEGER CHECK(approved_revision BETWEEN 1 AND spec_revision),
 build_id TEXT UNIQUE
);
-- Specify owns spec_revision/approved_revision. Worktrees alone sets build_id.
-- Both modify their columns inside the same transaction as their domain writes.
