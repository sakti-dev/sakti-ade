# Mission Leader retry

Read `AGENTS.md` and shared briefs guidance. Own the Leader retry domain and
dedicated wire handler. Parent owns Iroh dispatch and headless acceptance.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/approval/leader_retry.blood` | Start with the Rust request shape and terminal-state predicate. |
| `apps/host/src/missions/approval/{http,mod,store}.rs` | Match retry, operation replay, enqueue and the Specify/Build phase fences. |
| `apps/host-blood/src/missions/approval/inventory.blood` | Use the existing Leader attempt read projection. Coordinate if editing because Explore Report uses the same module. |
| `apps/host-blood/src/missions/specify/` | Identify the applicable runner path for the retried Leader and preserve cancellation and restart behavior. |

Example `{"method":"POST","path":"/v1/missions/<id>/leader-retries","body":{"request_id":"<uuid>","expected_attempt_id":"<uuid>"}}`.
Verify 202/200 and conflicting replay, exact attempt fencing, prior terminal
state, active Specify refusal, and Build freeze. Fresh admission must be
durable and wake a runnable path. Preserve visible attempt provenance and
report any remaining scheduler gap. The draft matches the simple Rust
predicate directly. Coordinate shared build and test runs.
