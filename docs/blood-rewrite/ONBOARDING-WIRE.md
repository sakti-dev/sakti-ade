# Project Onboarding over Iroh

What the rewritten UI sends and receives for one Project Onboarding flow,
in the order it needs it: lookup, prepare, start, follow-up, live output,
reconnect, diff review, explicit confirmation, and completion. The
[Rust Onboarding contract](../architecture/protocol.md#project-onboarding)
stays authoritative for validation, idempotency, and public fields. This
document records the sequence, the concrete envelopes, and what the Blood
Host serves today.

The standalone Blood Host uses a migrated database and creates its draft
under the Host data directory during Prepare. The parity harness uses a
fake Vibe ACP process and a real Psychoscript helper. The examples below
describe the reference contract.

## Standalone requests

The [parity harness](../../apps/host-blood/tests/projects_parity.py) starts
the Host with `SAKTI_BLOOD_DATA_DIR`, `SAKTI_BLOOD_PLAN_DB`, and
`SAKTI_BLOOD_CODEMODE_HELPER`. The fake provider submits JavaScript as
a session-scoped `_sakti/codemode` notification. It calls the
`onboarding_ready` binding, which prepares a review for the active
attempt. The client reads the review after the turn completes.

| Exchange | Standalone behavior |
| --- | --- |
| `POST /v1/projects/{id}/onboarding` | `prepare` creates or returns the same session and Mission ID. |
| `GET /v1/projects/{id}/onboarding` | Returns the stored session or `null`. |
| `GET /v1/missions/{id}` | Returns the Mission workflow, phase, and Project. |
| `GET /v1/missions/{id}/onboarding` | Returns the session projection, including transcript and pending proposal. |
| `GET /v1/missions/{id}/git` | Returns the current reviewed diff, if available. |
| `GET /v1/chat-stream/onboarding/{id}` | Returns a page of activity with its head cursor. |
| `POST /v1/missions/{id}/onboarding` | `start` and `message` take a client-supplied UUID in `attempt_id` and return the accepted turn. `start` rejects `commit_existing:true` with `409 confirmation_required`. |
| Provider notification | The helper runs JavaScript. The Host captures the managed draft and stores the reviewed diff for the active attempt. |
| Same Mission POST | `confirm` takes `proposal_id` and persists approval of the saved review. |
| Same Mission POST | `complete` takes `attempt` and returns `applied` or `already_applied` with the commit OID. |
| Subscribe to `onboarding/{mission_id}` | Returns committed turn activity and replays from `after_seq`. |

## Envelope

The transport shape is unchanged from
[Project → Plan](PROJECT-PLAN-WIRE.md#envelope). One Iroh stream carries
one request:

```json
{"method":"GET","path":"/v1/projects/aa0aaaaa-1111-4111-8111-111111111111/onboarding"}
```

```json
{"method":"POST","path":"/v1/missions/cc3ccccc-3333-4333-8333-333333333333/onboarding","body":{"action":"message","text":"Use Vite for the web app."}}
```

Every reply is one envelope with a numeric `status` and a JSON `body`.
Route errors carry one field, `{"code":"<error>"}`:

```json
{"status":409,"body":{"code":"stale_proposal"}}
```

Subscription frames are the activity envelope, not a request reply
([Subscribe](#7-subscribe-by-cursor)).

## Reference route status

| Exchange | Blood over Iroh | Contract |
| --- | --- | --- |
| Health | Served | [`protocol.md`](../architecture/protocol.md) |
| Reuse health for the version check | Served | Same |
| `GET /v1/projects/{id}/onboarding` | Standalone session read | [Project Onboarding](../architecture/protocol.md#project-onboarding) |
| `POST /v1/projects/{id}/onboarding` (`prepare`) | Standalone session creation | Same |
| `GET /v1/missions/{id}` (`workflow: "onboarding"`) | Standalone Mission read | Same |
| `GET` / `POST /v1/missions/{id}/onboarding` | Standalone requests above | Same |
| `GET /v1/missions/{id}/git` (reviewed diff) | Standalone Git read | [Mission Git](../architecture/protocol.md#mission-git) |
| `GET /v1/chat-stream/onboarding/{id}` | Standalone activity page | [Chat activity stream](../architecture/protocol.md#chat-activity-stream) |
| Subscribe `onboarding/<mission_id>` | Standalone replay | Same |

The Project registry row used by step 1 is already covered by the
[parity harness](../../apps/host-blood/tests/projects_parity.py); Onboarding
does not change it.

## 1. Health, then Project lookup

Open with the health probe exactly as Plan does. Version 1 identifies the
transport protocol. Standalone Onboarding is enabled by the Host configuration.

```json
{"protocol_version":1,"status":"ok"}
```

Look up the Project's setup Mission. This never creates one:

```json
{"method":"GET","path":"/v1/projects/aa0aaaaa-1111-4111-8111-111111111111/onboarding"}
```

Without a Mission the reply is a **preflight**: no `session`, the
checkout's current changes, and a snapshot token. `has_agents` and
`has_config` let the card disable Prepare before a request is sent.

```json
{"status":200,"body":{"mission_id":null,"session":null,"changes":{"token":"draft-snapshot-1","entries":["src/main.ts"],"can_commit":true},"has_agents":true,"has_config":true}}
```

Preflight and `changes` are read-only. The token is a snapshot marker, not
authorization ([Start](#4-start) does not treat it as one).

## 2. Prepare

`prepare` is atomic get-or-create. Reopening answers the same Mission and
its saved permission mode; a new Mission snapshots the requested mode.

```json
{"method":"POST","path":"/v1/projects/aa0aaaaa-1111-4111-8111-111111111111/onboarding","body":{"action":"prepare","permission_mode":"ask_for_approval"}}
```

```json
{"status":200,"body":{"mission_id":"cc3ccccc-3333-4333-8333-333333333333","session":{"project_id":"aa0aaaaa-1111-4111-8111-111111111111","mission_id":"cc3ccccc-3333-4333-8333-333333333333","attempt":"","permission_mode":"ask_for_approval","state":"discussing","history":[],"notice":null}}}
```

Prepare requires an available default agent. An unavailable default is
`422 agent_selection_unavailable` and creates nothing; an unreadable
checkout is `422 checkout_unavailable`; storage is `503 store_unavailable`.

## 3. Read the conversation

From here the UI targets the Mission, not the Project:

```json
{"method":"GET","path":"/v1/missions/cc3ccccc-3333-4333-8333-333333333333/onboarding"}
```

```json
{"status":200,"body":{"mission_id":"cc3ccccc-3333-4333-8333-333333333333","session":{"project_id":"aa0aaaaa-1111-4111-8111-111111111111","mission_id":"cc3ccccc-3333-4333-8333-333333333333","attempt":"dd4ddddd-4444-4444-8444-444444444444","permission_mode":"ask_for_approval","state":"discussing","history":[{"turn_id":"dd4ddddd-4444-4444-8444-444444444444","user":"Set up this project.","assistant":"I read the repository layout. Is Vite acceptable for the web app?"}],"branch":"sakti/onboarding-cc3ccccc","changes":{"entries":[{"path":"src/main.ts","status":"modified"}]},"proposal":null,"notice":null}}}
```

`state` is `discussing` (including a prepared Mission with no turns yet),
`running`, `ready`, `failed`, or `done`.
`attempt` identifies the current turn; stale commands name it and answer
`409 stale_attempt`. A `session: null` answer means "no Mission yet":
return to [Prepare](#2-prepare).

`GET /v1/missions/{id}` is the lighter read that exposes
`{"workflow":"onboarding","phase":"onboarding"}` for workspace routing.
Both routes are `Cache-Control: no-store`.

## 4. Start

Start accepts the first setup turn and answers `202` before the agent runs.
`commit_existing` is always `false`; committing the user's existing changes
is a separate explicit confirmation, not a Start flag.

```json
{"method":"POST","path":"/v1/missions/cc3ccccc-3333-4333-8333-333333333333/onboarding","body":{"action":"start","token":"draft-snapshot-1","commit_existing":false,"permission_mode":"ask_for_approval"}}
```

```json
{"status":202,"body":{"mission_id":"cc3ccccc-3333-4333-8333-333333333333","attempt":"dd4ddddd-4444-4444-8444-444444444444","state":"running"}}
```

Start is allowed once per Mission. A second Start while a turn runs is
`409 turn_in_progress`; `commit_existing:true` is refused with
`400 invalid_request`. The legacy `token` is metadata and never authorizes.

## 5. Follow up

A follow-up joins the same conversation. An optional `selection` changes
the next runtime, model, or options; it cannot modify a pending proposal,
grant a tool permission, or take over the current attempt.

```json
{"method":"POST","path":"/v1/missions/cc3ccccc-3333-4333-8333-333333333333/onboarding","body":{"action":"message","text":"Use Vite. Keep the existing scripts.","selection":{"configuration":{"agent_id":"vibe","model":"mistral-medium-3","options":{}},"profile_id":null}}}
```

```json
{"status":202,"body":{"mission_id":"cc3ccccc-3333-4333-8333-333333333333","attempt":"ee5eeeee-5555-4555-8555-555555555555","state":"running"}}
```

Message requires a prior Start. A stale or changed attempt is
`409 stale_attempt`; an unavailable selection is
`422 agent_selection_unavailable` and does not start anything.

Changing only the mode between turns uses the dedicated action:

```json
{"method":"POST","path":"/v1/missions/cc3ccccc-3333-4333-8333-333333333333/onboarding","body":{"action":"set_permission_mode","attempt":"dd4ddddd-4444-4444-8444-444444444444","permission_mode":"accept_edits"}}
```

`{"permission_mode":"accept_edits"}` comes back from a successful change.
A stale attempt or an active turn is `409`.

Stopping the current turn uses the same attempt check:

```json
{"method":"POST","path":"/v1/missions/cc3ccccc-3333-4333-8333-333333333333/onboarding","body":{"action":"stop","attempt":"dd4ddddd-4444-4444-8444-444444444444"}}
```

A stopped turn is committed as interrupted; committed partial text stays
visible and is never replayed as a completed answer.

## 6. Live output

While `state` is `running` or `discussing`, the UI polls
`GET /v1/missions/{id}/onboarding` every 500 ms. Assistant text may also
arrive on the conversation subscription, which is the activity stream, not
a request reply.

```json
{"type":"subscribe","scope":"onboarding","id":"cc3ccccc-3333-4333-8333-333333333333","after_seq":7}
```

```json
{"seq":8,"scope":"onboarding","id":"cc3ccccc-3333-4333-8333-333333333333","turn_id":"dd4ddddd-4444-4444-8444-444444444444","ts_ms":1730000000123,"event":{"type":"turn_started"}}
{"seq":9,"scope":"onboarding","id":"cc3ccccc-3333-4333-8333-333333333333","turn_id":"dd4ddddd-4444-4444-8444-444444444444","ts_ms":1730000000180,"event":{"type":"text_delta","delta":"I read the repository layout."}}
{"seq":10,"scope":"onboarding","id":"cc3ccccc-3333-4333-8333-333333333333","turn_id":"dd4ddddd-4444-4444-8444-444444444444","ts_ms":1730000000999,"event":{"type":"turn_finished","status":"completed","error":null}}
```

Advance the cursor only after applying a frame; discard duplicates by
`seq`. Polling and the stream may deliver the same text — the transcript
read replaces the whole history, so no cursor is needed for history.

## 7. Subscribe by cursor and reconnect

Reconnect with the last applied sequence. The request shape is the existing
one; only `scope` and `id` change.

```json
{"type":"subscribe","scope":"onboarding","id":"cc3ccccc-3333-4333-8333-333333333333","after_seq":10}
```

A cursor ahead of the Host's head, or history the Host can no longer
replay, ends the stream with a terminal frame:

```json
{"seq":12,"scope":"onboarding","id":"cc3ccccc-3333-4333-8333-333333333333","turn_id":"","ts_ms":0,"event":{"type":"resync_required","reason":"cursor ahead of head"}}
```

The client then reloads the HTTP projection and resubscribes from the head
cursor it reports:

```json
{"method":"GET","path":"/v1/chat-stream/onboarding/cc3ccccc-3333-4333-8333-333333333333"}
```

```json
{"status":200,"body":{"cursor":11,"before":null,"events":[{"seq":11,"scope":"onboarding","id":"cc3ccccc-3333-4333-8333-333333333333","turn_id":"dd4ddddd-4444-4444-8444-444444444444","ts_ms":1730000002000,"event":{"type":"text_delta","delta":" Vite works."}}]}}
```

Events inside a page ascend by `seq`; pages are newest-turn first. Keep the
returned `cursor` for live replay. A Host restart preserves committed
watermarks; it does not preserve the in-memory replay ring.

## 8. Diff review

When the agent calls `onboarding.ready`, the changes it staged become a
review. Displaying a review is read-only and distinct from both permission
to run a tool and confirmation to apply the changes.

```json
{"method":"GET","path":"/v1/missions/cc3ccccc-3333-4333-8333-333333333333/git"}
```

```json
{"status":200,"body":{"mission_id":"cc3ccccc-3333-4333-8333-333333333333","workflow":"onboarding","projects":[{"project_id":"aa0aaaaa-1111-4111-8111-111111111111","name":"sakti","status":"ready","changes":{"integrated":{"entries":[],"diff":""},"staged":{"entries":[{"path":"package.json","status":"modified"}],"diff":"diff --git a/package.json b/package.json\n…"},"unstaged":{"entries":[],"diff":""},"untracked":{"entries":["vite.config.ts"],"diff":""}},"workers":[]}],"incomplete":false}}
```

The conversation read carries the review's public identity at the same
time: `proposal.id`, `proposal.confirmed`, `proposal.summary`, and the
relative `proposal.paths`. The Host keeps the draft root, the Git common
directory, and absolute paths private; the UI renders only relative paths
and the diff. Browsing the draft uses
`GET /v1/missions/{id}/projects/{project_id}/files`, and an Onboarding
Mission without an active draft answers `worktree_not_ready`.

`GET` and `onboarding.ready` never mutate the checkout. Capture and
preflight in the [review contract](ONBOARDING-INTERFACES.md#review-and-confirmation)
are read-only as well.

## 9. Explicit confirmation and completion

Confirming the proposal is a human action on the exact current review. A
selection change cannot approve a draft, and a preflight token is not a
confirmation.

```json
{"method":"POST","path":"/v1/missions/cc3ccccc-3333-4333-8333-333333333333/onboarding","body":{"action":"confirm","proposal_id":"ff6fffff-6666-4666-8666-666666666666"}}
```

```json
{"status":200,"body":{"mission_id":"cc3ccccc-3333-4333-8333-333333333333","attempt":"dd4ddddd-4444-4444-8444-444444444444","proposal":{"id":"ff6fffff-6666-4666-8666-666666666666","confirmed":true,"paths":["package.json","vite.config.ts"]},"state":"ready"}}
```

Confirmation records the decision; it does not apply the changes.
Completion applies the reviewed commit to the local target branch and
fast-forwards it, preserving unrelated edits:

```json
{"method":"POST","path":"/v1/missions/cc3ccccc-3333-4333-8333-333333333333/onboarding","body":{"action":"complete","attempt":"dd4ddddd-4444-4444-8444-444444444444"}}
```

```json
{"status":200,"body":{"mission_id":"cc3ccccc-3333-4333-8333-333333333333","attempt":"dd4ddddd-4444-4444-8444-444444444444","state":"done","proposal":{"id":"ff6fffff-6666-4666-8666-666666666666","confirmed":true}}}
```

Repeating `complete` for the same review is safe and returns the applied
commit (`ReviewResult.AlreadyApplied`). Completion rechecks the checkout,
the target, and the draft at mutation time.

## Three different decisions

The UI must not collapse these into one button.

| Decision | Wire | Effect |
| --- | --- | --- |
| Show a reviewed diff | `GET /v1/missions/{id}/git`, conversation `proposal`/`changes` | Read-only display of relative paths and the diff |
| Allow one agent tool call | `approval_pending` activity frame, then `POST /v1/codemode/approvals/{approval_id}` with `{"decision":"approve"}` | Admits that call for this attempt; `approval_resolved` echoes the decision. A mode change is not an approval. |
| Apply reviewed Git changes | `{"action":"confirm","proposal_id":"…"}` then `{"action":"complete","attempt":"…"}` | Records the human decision, then applies the exact reviewed commit |

A pending tool approval is not confirmation of a proposal, and
confirmation never grants a tool permission. Both are separate from the
saved `permission_mode`, which only seeds later tool policy.

## Conflicts

| Answer | When |
| --- | --- |
| `409 stale_attempt` | The action names an attempt that is no longer current |
| `409 stale_proposal` | Confirming a proposal that is no longer the current review |
| `409 turn_in_progress` | A new turn while one runs |
| `409 conflict` with `paths` | Completion found a rewritten branch, changed draft, or path conflict |
| `400 invalid_request` | Malformed body, unknown action, or `commit_existing:true` |
| `422 agent_selection_unavailable` | Default or requested selection is unavailable |
| `422 checkout_unavailable` | The registered checkout cannot be read |
| `503 store_unavailable` | Storage could not complete the request |

A conflict preserves the draft and changes nothing; the UI re-reads the
conversation and the reviewed diff before offering confirmation again.
Stale commands are rejected from saved state before Git runs.

## Vibe startup requirements

The [Blood Vibe adapter](../../apps/host-blood/src/harnesses/providers/vibe/acp.blood) is the
runtime this flow starts. Its focused tests
([`vibe_tests.blood`](../../apps/host-blood/src/harnesses/providers/vibe/__test__/vibe_tests.blood))
drive a fake ACP process; the startup facts below are what Onboarding must
provide, not something the adapter derives.

- **Program and arguments.** The adapter runs exactly the command it is
  given and speaks newline-delimited JSON-RPC 2.0 over stdio. The managed
  runtime is `vibe` with the `acp` argument; tests use `/bin/sh -c`.
  `initialize` must answer `protocolVersion: 1`.
- **Private provider cwd.** `session/new` receives the adapter's `cwd`
  unchanged (or `.` when empty). Each turn needs a fresh, empty directory
  outside the Project worktree. The Rust harness rejects a cwd with
  `.agents`/`.vibe` and stops project-configuration discovery at its Host
  data directory; the Blood slice forwards what it is given, so the
  coordinator owns that placement.
- **Profile.** The managed profile is the only supported one in this slice:
  a non-null `profile_id` is `Unavailable`. `VIBE_HOME` preparation, model
  catalog seeding, and the Code Mode profile stay with the Rust harness.
  Integration must set `VIBE_HOME` to a private directory; the Blood
  adapter inherits the ambient environment.
- **Selection.** `agent_id` must be `"vibe"`. A model is optional and
  accepted as a well-formed token up to 256 bytes (control characters and
  blank text rejected); the provider settles it at `session/set_model`, and
  a different `currentModelId` in the reply is `Unavailable`. Options are
  limited to the reasoning names (`thinking`, `reasoning`,
  `reasoning_effort`, `thought_level`, and their variants), at most eight
  entries, values up to 256 bytes. Anything else is `Unavailable` rather
  than silently ignored.
- **One session per start, one turn per run.** Each `start` spawns one
  provider process and issues exactly one `session/new` with
  `mcpServers: []`. A second start before `close` is a typed failure.
  Session resumption, `session/load`, and scoped repository evidence are
  not in this slice.
- **Auth.** `_auth/status` must report `authenticated: true` with a null
  `configError`. A missing or expired login on any setup call (`-32000`)
  or an unauthenticated status is `AuthRequired`; a config error or a
  missing runtime is `Unavailable`.

## Opt-in Vibe smoke check

The adapter can be exercised against an approved Vibe account, but that is
a manual, opt-in check and is **not run** here. It stays out of the test
suite so no credentialed call happens by default.

Preconditions: an authorized account, an installed managed runtime, and an
inert local prompt with no repository access.

1. Set `SAKTI_VIBE_SMOKE=1` plus `VIBE_HOME` pointing at a disposable
   private profile. Keep that directory outside any Project worktree.
2. Run `nix develop -c blood test src/harnesses/providers/vibe/__test__/vibe_smoke_tests.blood`
   in `apps/host-blood` — the file is skipped unless `SAKTI_VIBE_SMOKE=1`.
3. Record only: availability, whether a fresh session opened, that text
   deltas arrived in order, and that the turn completed. Never copy
   account identifiers, provider stdout, or profile files into fixtures or
   logs.

Status: **not run** in this slice; the fake-ACP tests cover the same
behavior without credentials.

## Integration gaps

- The Onboarding store uses the Host migration and shares the migrated
  activity journal. The managed path provisions its own draft and runs
  Code Mode through the disposable helper. The current harness submits
  scripts through fake ACP. Production provider tool discovery and scoped
  workspace editing tools remain open.
- The reference preflight fields, Git snapshot metadata, and remaining
  actions such as Stop and permission-mode changes remain open.
- Managed `VIBE_HOME`, model-catalog seeding, provider diagnostics, and a
  credentialed Vibe run remain open.
