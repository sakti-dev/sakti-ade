# First Build and Work Slice

Start from the approved, single-Project Specify revision used by the
standalone Host. An explicit Build request identifies that revision and
one deliverable. The Host durably binds the Build to the approved
revision and a frozen Project base. Exact retries return the same Build
and changed requests with the same ID fail. A stale or unapproved
revision cannot launch work.

The Build produces one Work Slice for the selected deliverable. A
durable claim assigns an attempt and consumes the available Worker slot.
The Worker operates in a dedicated worktree with the grant bound to
that attempt. A terminal result preserves the diff for inspection.
Restart interrupts an active attempt and preserves its worktree. The
scheduler keeps completed Worker output distinct from integrated work.

The integration owner owns cross-lane interfaces and wiring, build
migration metadata, and combined verification. A separate Iroh client
will start a Build, see one fake ACP Worker edit its worktree, read its
diff and terminal state, then reopen the Host and replay the Build
request and activity. Verify that the Project checkout stays intact and
the repeat does not launch a new Worker.

For this wave, the single-slice request is a scoped Blood flow. The Rust
Host launch contract also carries orchestration approval and frozen
verification inputs. Verify and Merge are later slices.

## Worker lanes

| Brief | First check |
| --- | --- |
| [Build admission](admission.md) | Repeat approval and get one Build ID. |
| [Work Slice scheduling](scheduler.md) | Claim once and keep completed output awaiting integration. |
| [Worker and worktree](worker.md) | Run a fake Worker in a worktree at the frozen base. |
| [Iroh](iroh.md) | Read one Build through a fake coordinator. |

Build admission owns the durable authorization. Scheduling owns
idempotent materialization, claim, result, and activity. The integration
runner calls those operations using the stored authorization, runs the
Worker only after a fresh claim, and uses the persisted view for replay.
Use scope `worker` with the Build ID as the stream identity and the attempt ID as the turn identity.
Iroh takes a Mission ID and resolves its Build before querying slices.
The private worktree path stays inside the Host.

## Translation record

Reference revision `cd4727e5`. In the pinned Nix shell, the integration
owner ran these commands with the local Forge-enabled driver and the
nightly and library environment from the Blood Anything typed guide.

```sh
ba=.agents/skills/blood-anything/scripts/ba.py
out=.scratch/blood-rewrite/build
python3 "$ba" translate crates/scheduler/Cargo.toml "$out/scheduler" --rustc
python3 "$ba" translate crates/protocol/Cargo.toml "$out/protocol" --rustc
```

- Scheduler generated **0 of 4** active bodies. Its output includes
  types, derived debug formatting, and four blocker notes. The package
  passed `blood check`. There were no runtime comparisons.
- Protocol generated **25 of 38** active bodies across the crate. Its
  Build module contributes wire types, and the coverage validator and
  Build-step projection are TODOs. The lane briefs identify the useful
  Rust references. No generated protocol body is required by this wave.

Artifact paths below are relative to the shared checkout. The integration
owner tracks worker status and fills slots as completions arrive, starting
two staggered Pi Wireloop DeepSeek workers. Record any 429 and its
cooldown before retrying. Worker handoffs include the translation
retrospective in the [shared worker guidance](../README.md).

## Integration assignments

- [Build migration](integration-migration.md) owns the Reylo schema and
  verifies fresh and upgraded databases.
- [Build Iroh registration](integration-iroh.md) owns Build dispatch and
  subscriptions. Use `scope = worker`, `id = build_id`, and
  `turn_id = attempt_id` for this wave, matching the durable journal.

The integration owner owns the tick runner and combined Iroh parity run.
