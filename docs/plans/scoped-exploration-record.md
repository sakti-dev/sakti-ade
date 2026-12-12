# Durable scoped exploration and its Plan card

Status: integrated implementation contract. The Host persists separate Exploration
records, serves their lookup route, and the Client links them from Plan cards.
Scoped turns have durable Exploration IDs; unscoped turns retain null references.
The shared batch assembly is described in `parallel-plan-services.md`.

## Outcome

A message with selected Projects creates a separate Exploration linked to that
Plan turn. Its card opens the same persisted record after Client or Host restart.
An ordinary message with no selected Projects creates no Exploration. A future
Mission proposal can reference an Exploration by ID, preserving the findings and
commits that informed the proposal.

For this milestone, one scoped turn creates exactly one Exploration. It runs
inside the existing single-turn worker. Independent scheduling, multiple
explorations per turn, retry actions, and Mission creation remain later work.
Separate identity enables those features without committing to their UX now.

## Current baseline

- `apps/host/src/plan/store.rs` uses SQLite schema version 1, with
  `plan_turns` and `plan_turn_projects`.
- `crates/protocol/src/plan.rs::PlanTurn` exposes `project_scope`, status,
  partial assistant text, and error provenance.
- `apps/host/src/plan/explore.rs` orchestrates bounded committed evidence.
- `apps/client/src/plan-api.ts` validates turn responses and `PlanScreen.tsx`
  renders the transcript.

Keep existing duplicate-submission rules, scope limits, commit pinning, evidence
budgets, and the separation between private selection output and visible answers.

## Storage contract

Implement migration 1 to 2 transactionally under the existing Host lock. Preserve
the version-zero migration path, then apply this migration. Enable foreign keys
on every connection.

Create `explorations` with these columns:

| Column | SQLite representation and rule |
| --- | --- |
| exploration_id | TEXT PRIMARY KEY, Host-issued lowercase UUID v4 |
| request_id | TEXT NOT NULL UNIQUE REFERENCES plan_turns(request_id) |
| status | TEXT NOT NULL, running/completed/failed/interrupted |
| findings_text | TEXT NOT NULL DEFAULT '', visible answer only |
| error_code | TEXT nullable, same vocabulary as PlanTurnErrorCode |
| error_project_id | TEXT nullable REFERENCES projects(project_id) |

Rename `plan_turn_projects` to `exploration_projects`, replacing its request ID
foreign key with `exploration_id REFERENCES explorations(exploration_id)`.
Preserve `project_id`, the saved Project `name`, and nullable `commit_id`.
The primary key is `(exploration_id, project_id)`. This becomes the single source
of scope provenance. Continue deriving `PlanTurn.project_scope` from these rows
for compatibility; do not maintain two writable copies of scope.

For each existing scoped turn, create one Exploration and copy its status,
visible assistant text, error, Project names and pinned commits verbatim. Assign
its ID once during migration. Unscoped turns remain without an Exploration.
Do not fabricate original timestamps: this slice uses existing durable turn order
and does not require timestamps in its wire contract.

The status/error consistency constraints match the existing turn constraints.
A project error must identify a member of that Exploration's scope. Enforce
membership inside the same transaction that records the failure.

At new scoped submission acceptance, create the turn, Exploration, and membership
rows in one transaction. Repeating the same request returns the existing
Exploration ID without resolving commits again. A rejected submission leaves no
Exploration behind.

Commit pinning updates each member once before its inventory reaches the model.
Append each visible answer chunk to the turn and Exploration in one transaction;
`findings_text` equals the originating turn's `assistant_text` in this milestone.
Finish both records atomically. Never persist private selection replies as findings.
No database transaction spans an ACP request.

Startup recovery atomically interrupts unfinished turns and their Explorations
with `host_interrupted`, retaining partial findings and pinned commits. Completed
records stay completed. Neither reconnect nor startup executes them again.

## Wire contract

`crates/protocol/src/exploration.rs` owns the frozen Rust wire declarations.
The later Client task owns `apps/client/src/explorations-api.ts`, which must
validate all the Exploration fields below. The existing `PlanProject` and
error vocabulary retain their meanings. Serde does not validate cross-field
semantics; see the [fixture manifest](../../tests/fixtures/protocol/exploration/README.md)
for the exact Rust/Client distinction.

```ts
interface Exploration {
  exploration_id: string;
  request_id: string;
  status: "running" | "completed" | "failed" | "interrupted";
  findings_text: string;
  error_code: PlanTurnErrorCode | null;
  error_project_id: string | null;
  project_scope: PlanProject[];
}

// Add to the existing PlanTurn response, including POST/replay responses:
// exploration_id: string | null;
```

`PlanTurnErrorCode` here means the exact values already documented in
`docs/architecture/protocol.md`; `PlanProject` is
`{ project_id: string; name: string; commit: string | null }`.
New Host responses always include `exploration_id`. Client decoding accepts an
absent field from the previous Host as null. No card is inferred from reply text.

| Request | Response |
| --- | --- |
| GET /v1/explorations/{exploration_id} | 200 with Exploration |
| Malformed UUID | 400, {"code":"invalid_request"} |
| Valid but unknown UUID | 404, {"code":"exploration_not_found"} |
| Store failure | 503, {"code":"store_unavailable"} |

Use JSON and `Cache-Control: no-store`. Normalize UUID spelling like existing
Plan routes. There is no create, retry, list, or delete Exploration route in this
slice: scoped Plan submission owns creation.

`GET /v1/plan` and existing submission/replay responses retain their other fields
and status codes. Health stays at protocol version 1 for these additive fields
and routes. Read the Plan snapshot in one transaction, so the turn's reference
and derived scope describe the same committed state.

## Card behavior

Render one keyboard-accessible **View exploration** action on a turn with a
non-null exploration ID. It opens an inline detail view backed by the GET route;
Back returns to the same transcript location. Keep the composer draft and Project
selection intact. This introduces no new global sidebar item.

The detail view names participating Projects, shows full pinned commits, status,
and findings, including retained partial findings on failure or interruption.
Use clear labels: **Exploring**, **Completed**, **Failed**, **Interrupted**.
Do not equate a completed exploration with an approved Mission.

Poll the open record every 500 ms while it is running, stopping on terminal state
or view disposal. Network errors preserve the last loaded content and offer
**Check again**. Unknown records show **Exploration unavailable**, with Back.
Do not automatically resubmit a turn when opening its card.

Use the existing app controls and theme tokens. Opening details and status updates
have no decorative motion; keep focus stable as findings grow. Verify keyboard
opening, Back, reconnect, and light/dark appearance in the native Client.

## Implementation boundaries and order

1. **Contract publication (this patch):** the protocol owner publishes the
   declarations, Plan turn compatibility field, and wire tests. The immutable
   shared inputs in `tests/fixtures/protocol/exploration/` are:
   - Records: `running.json`, `completed.json`, `failed.json`, `interrupted.json`.
   - Turns: `scoped-turn.json`, `unscoped-turn.json`, `legacy-turn.json`.
   - HTTP errors: `invalid-request.json`, `not-found.json`, `store-unavailable.json`.
   - Rejections: `invalid-status.json`, `invalid-scope-type.json`, `invalid-id.json`,
     `invalid-state.json`, `invalid-member.json`, `missing-findings.json`.
2. **Host runtime (future):** Host owner changes `apps/host/` and
   `scripts/smoke-plan.sh`: schema 1-to-2 migration, transactions, GET route,
   scope derivation, recovery, and smoke assertions against the frozen contract.
3. **Client runtime (future):** Client owner changes `apps/client/` and
   `DESIGN.md`: validated API, linked accessible card, detail view, and tests
   against the shared fixtures. Host and Client may proceed in parallel from
   the integrated contract snapshot; both treat the protocol crate and fixture
   directory as read-only.
4. **Integration (future):** the integrator verifies the contract first and
   freezes a clean snapshot for both workers. The integrator owns root manifests
   and lockfiles, joins the runtime patches, and verifies interoperability.

Do not implement Mission references yet. Update the Mission proposal draft to
require explicit exploration IDs in its eventual frozen contract.

## Acceptance and verification

- Zero-Project chat has a null reference and no Exploration row or card.
- A two-Project message creates one Exploration; duplicate submission and a lost
  acceptance response recover the same ID and do not start another execution.
- The card and detail survive Client close/reopen and Host restart. A running
  record becomes interrupted, preserving its partial findings and pinned commits.
- Migration of real version-zero and version-one databases preserves exact text,
  turn order, partial errors, and scope; reopening never assigns replacement IDs.
- Snapshot, detail, and turn show matching findings/status after each transaction.
- Invalid/missing IDs and store errors match the frozen HTTP fixtures.
- Scope-based model history rules and all existing budget/security checks remain.

Run the integrated Rust checks and Client checks listed in AGENTS.md, including
`scripts/smoke-host.sh`, the extended `scripts/smoke-plan.sh`, `nsh check apps/client`,
and `nsh test apps/client`. Run the native Linux card/reconnect acceptance separately;
headless tests do not verify actual layout, focus, or the native folder chooser.
