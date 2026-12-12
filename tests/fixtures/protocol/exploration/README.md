# Shared Exploration JSON fixtures

These are frozen contract examples, not a running server. Rust wire tests read
these files with `include_str!`; future Host and Client tests should consume
the same files. The Exploration endpoint, persistence, and Client card are not
implemented by the contract patch.

In the table, **lookup** is planned `GET /v1/explorations/{exploration_id}`;
**Plan turn** is a turn in `GET /v1/plan` (HTTP 200) or the body of a successful
`POST /v1/plan/turns` replay (HTTP 200). Invalid response fixtures simulate a
corrupt HTTP 200 for decoder tests; the Host must not serve them.

| Fixture | Request / status | Validity and expected result |
| --- | --- | --- |
| `running.json` | Lookup of running record / 200 | Accept; two Projects with null commits, empty findings and null errors. |
| `completed.json` | Lookup of completed record / 200 | Accept; two full commits, visible findings and null errors. |
| `failed.json` | Lookup of failed record / 200 | Accept; preserve partial findings and API's pin. Desktop is unresolved and named by `project_unavailable`. |
| `interrupted.json` | Lookup after interruption / 200 | Accept; preserve partial findings and pin, `host_interrupted`, null failure Project. |
| `scoped-turn.json` | Plan turn / 200 | Accept; link to `completed.json` with the same request ID, scope and findings. |
| `unscoped-turn.json` | Plan turn / 200 | Accept; empty scope and explicit null link. |
| `legacy-turn.json` | Plan turn from older Host / 200 | Accept; absent link decodes as null, and Rust reserializes it as explicit null. |
| `invalid-request.json` | Lookup with malformed ID / 400 | Valid error body: `invalid_request`. |
| `not-found.json` | Lookup with valid unknown ID / 404 | Valid error body: `exploration_not_found`. |
| `store-unavailable.json` | Lookup when storage fails / 503 | Valid error body: `store_unavailable`. |
| `invalid-status.json` | Lookup with corrupt body / 200 | Reject in both Rust serde and Client: unknown status. |
| `invalid-scope-type.json` | Lookup with corrupt body / 200 | Reject in both Rust serde and Client: scope is a string, not an array. |
| `invalid-id.json` | Lookup with corrupt body / 200 | Rust serde accepts a string; Client must reject malformed UUID. Host must not emit it. |
| `invalid-state.json` | Lookup with corrupt body / 200 | Rust serde accepts the known enum values; Client must reject a completed record with a failure code. Host must not emit it. |
| `invalid-member.json` | Lookup with corrupt body / 200 | Rust serde accepts the Project ID string; Client must reject a failure Project outside scope. Host must enforce membership. |
| `missing-findings.json` | Lookup with corrupt body / 200 | Reject in both Rust serde and Client: required `findings_text` is missing. |

All Exploration fields, including each `PlanProject.commit`, are required on the
wire. Nullable fields are explicit JSON nulls when unset. Derived Rust serde
can still deserialize an omitted `Option` as `None`; this is not a semantic
validator. The future Client must check key presence, UUIDs, a canonical
nonempty scope of at most eight Projects, full lowercase 40- or 64-character
Git commit IDs, state/error consistency, and failure Project membership. The
Host validates request IDs and enforces persisted state/scope relationships.
The new `PlanTurn.exploration_id` field alone accepts absence from an older
Host as the backward-compatible equivalent of null; existing Plan fields
retain their original contracts.
