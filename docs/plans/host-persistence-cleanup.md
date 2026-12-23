# Host persistence cleanup

Planning baseline is commit `3b95ad91`, the SQLx and Reylo cutover. This plan covers Host persistence, restart behavior, test fixtures, and query generation. It preserves the existing HTTP and WebSocket contracts, permission semantics, migration history, and data already written by Reylo-managed releases. A pre-Reylo database continues to receive the existing fresh-directory instruction. Use disposable data directories for tests and keep the user's `~/.sakti` untouched.

Implementation resumed in the main checkout after parallel worktrees drove duplicate compilations. The work-package descriptions below record the original ownership plan. Run verification serially across commands. With Forge's fast runner, use `--build-jobs` for compilation concurrency and `-j` for test concurrency.

The feature moves, generated outbox queries, and recovery SQL split are implemented. Standalone integrations now mount the database modules directly. The Agents pilot and outbox unit test run against the embedded production migrations. Remaining standalone suites still seed partial schemas, so the fixture conversion and removal of their schema probes are open. The workspace run passed 4,164 enabled tests with 93 skipped.

## Target ownership

```text
apps/host/
├── reylo/                         # Schema, immutable migration history, lock
├── src/
│   ├── db/
│   │   ├── mod.rs                  # Declares infrastructure modules
│   │   ├── connection.rs           # SQLite open policies and write admission
│   │   ├── migrate.rs              # Embedded Reylo deploy and verification
│   │   └── recovery.rs             # Startup ordering and transaction ownership
│   ├── conversations/
│   │   ├── activity/               # Shared turn and tool activity
│   │   └── context/                # Capture, raw events, read snapshots, HTTP
│   ├── toolkits/codemode/store/     # Runs, scratch state, approvals, Bash receipts
│   ├── projects/onboarding/        # Draft persistence and completion outbox
│   ├── missions/                   # Mission permissions and lifecycle persistence
│   ├── plan/                       # Captain persistence and recovery target
│   └── ws/                         # Durable stream journal and replay
└── tests/                         # Real-binary tests and disposable fixtures
```

- The startup coordinator owns cross-feature ordering and the transaction for the existing central recovery batch. Feature modules own their recovery SQL, state transitions, and row mapping. Preserve existing transaction boundaries for separate startup steps and run only the relevant steps at each entry point.
- Query modules are private to their owner. Each generated query set has an adjacent SQL input directory. HTTP and WebSocket adapters call store operations and preserve their public response and error mapping. Cross-feature callers use narrow operations with typed inputs, including transaction-scoped operations when a change must commit atomically.
- Database-backed tests use the embedded production schema by default. Put tests that need private interfaces alongside the production module. Keep external integration suites at the binary or other existing supported entry point. Deliberately broken, legacy, or minimal schemas may live in named tests that exercise those specific conditions.
- Keep a concrete SQLx connection seam. Avoid a persistence crate, generic repository abstraction, or pool migration as part of this work. Existing startup lock, read-only options, write admission, Merge durability, busy policies, and ordering are the baseline. Any intentional change gets its own test and explanation.

## Worker routing and integration

Use `opencode/deepseek-v4.1-flash-free` for implementation workers. If the model is unavailable or the provider reports quota or rate limits, use the configured Wireloop DeepSeek model. Resolve its exact ID from the worker environment before launching it. Record the model used and any fallback in each work package report. If both are unavailable, report the affected package and continue any independent work that can run with the requested models.

The configured fallback is `wireloop/deepseek-v4.1-flash-1214`. The fixture pilot switched to it after OpenCode reported that the free usage limit had been reached.

Run independent packages in separate worktrees, up to six concurrent workers. Start each wave from the integrated commit of its prerequisite wave. Workers own the paths listed below and report any necessary change outside their paths for integration. The integration owner exclusively edits shared module declarations, cross-feature imports that overlap, the query generation registry, and shared fixtures/configuration. For moves that leave old call sites, the integration owner may use a temporary forwarding import and removes it before final verification.

For each package, hand back the commit or patch, changed paths, test commands and results, and any assembly changes. Keep behavioral fixes separate from file moves where possible. Run the focused tests after each package lands and the Host suite after each integrated wave. Merge a wave only after its combined build and focused tests pass. Independent work can start once its own prerequisites are integrated.

## Wave 1 · Reproduce and fix correctness issues

Parallel packages **1A–1D**. The integration owner handles common entry points and settles the shared fixture interface.

### 1A · Linux data paths

**Owns** Host path configuration and common connection/migration options, plus the byte-path case in `host_db_migrations`.

- Reproduce with a disposable data directory containing a non-UTF-8 filename byte and with a valid UTF-8 path that contains SQLite URI metacharacters.
- Implement byte-preserving SQLite filename handling on Linux. Evaluate a correctly percent-encoded local SQLite file URI against the SQLx version in the repository. Keep OS paths for directory identity, the Host lock, file permissions, and filesystem operations. Route migration, read-only, write, and journal connections through the same proven filename conversion and preserve their flags. Have 1B consume the agreed connection seam during integration.
- Test actual Host startup, a write and restart, and read-only behavior. Verify that the database opens at the intended path, that unrelated files are untouched, and that the lock still prevents a second Host from using the same data directory. Escalate a driver limitation with the reproduction if byte-preserving behavior cannot be made reliable.

The real Host test opened and migrated the byte path with SQLite, then ACP panicked while serializing that working directory into JSON. Host startup validates UTF-8 before opening SQLite or launching providers. A separate acceptance case covers UTF-8 directory names with URI metacharacters across a write and restart.

### 1B · Durable chat stream under SQLite contention

**Owns** `src/ws/` and journal contention tests. The integration owner owns the onboarding end-to-end test when multiple packages need it.

- Capture the failing operation and extended SQLite code in the parallel recovery test. Add a deterministic regression using a competing connection and a controlled lock release. Verify whether failure is at writer admission, statement execution, or commit. Inspect journal mode, timeout, and the synchronous wait under the stream registry mutex before selecting a fix.
- Keep persistence ahead of publication. Preserve stream sequence, durable cursor, replay, subscriber order, and delta coalescing. Test both a transient lock that clears and an exhausted write. An exhausted write must be observable by the publishing path, with no success broadcast or cursor advance for the missing event.
- Use bounded lock handling. Keep admission retry separate from effects that may have committed. If evidence calls for a shared journal-mode or connection policy change, coordinate it with 1A and include real-Host restart and contention coverage. Run the onboarding recovery test under contention after the merge. An isolated pass alone does not close this issue.

The journal tests passed with bounded waits and durable sequence handling. The parallel Agent Toolkit suite still had store failures with rollback journaling. After Host startup enabled WAL on the verified schema, the combined migration and Agent Toolkit run passed all 23 enabled tests at its original parallelism. The migration tests cover persisted journal mode across restart.

### 1C · One production Bash receipt recovery path

**Owns** `src/db/codemode/bash_output*`, Bash-only recovery SQL inputs, and the Bash crash test. The integration owner edits the central recovery call site and regenerates its query set.

- Extract one feature-owned recovery operation that accepts the caller's SQLite transaction and data root. Keep blocking filesystem inspection off async workers. Reuse the production queries and filesystem checks from the crash test.
- Preserve semantics for a persisted partial prefix, an already settled receipt, a missing or replaced file, and unrelated orphan files. Exercise restart twice and check that durable state remains consistent. Capture SQL and filesystem partial-failure behavior and preserve recoverability if SQL commits fail after file inspection.
- Run the crash test through the shared recovery operation or real Host startup using the Reylo schema. Remove the test-only duplicate receipt updates.

### 1D · Production-schema fixture and test placement pilot

**Owns** a new test-only fixture module and one small service suite selected at wave start. Avoid the migration, Bash crash, journal, and onboarding tests owned by the other packages.

- Initialize a fresh temporary SQLite database with the embedded migration path. Make fixture seed data explicit and keep optimized in-memory tests only where they can use the same schema semantics. Avoid live provider setup for store tests.
- Prove the pattern on one path-mounted suite. Put private-interface coverage in the production crate's test modules and exercise external behavior through the Host binary where applicable. Keep the same assertions and isolate environment variables and files per test.
- Hand back the fixture interface and an inventory of every direct or transitive path mount of `db/shared.rs`, the SQL fixture files that still have consumers, the Build test alias, and any production table probes kept solely to support partial fixtures.

## Wave 2 · Feature ownership moves

Run **2A–2F** in parallel on the integrated Wave 1 commit. Workers move code and SQL within their ownership. The integration owner wires callers and regenerates bindings after applying the moves. Treat type and field changes as defects unless needed to preserve the existing behavior through the new module interface.

| Package | Owns | Completion checks |
| --- | --- | --- |
| **2A Context Inspector** | `db/conversation_context.rs`, `db/raw_context.rs`, context SQL and generated module, `context_http.rs` | Move capture, raw events, snapshot reads and row decoding into `conversations/context`. Keep prepared inputs, tool results, redaction, missing-context responses, pagination and no-store behavior. Preserve a single read snapshot where the current endpoint uses one. |
| **2B Code Mode** | Code Mode persistence, approvals, Bash receipts, overflow files, their queries and fixtures | Move persistence into `toolkits/codemode/store/`. Keep run settlement, scratch changes and overflow receipt atomic. Keep approval transactions and statuses, Bash output identity and scoped retrieval. Leave the extracted onboarding notification block for 2C and the central approval/activity call-site wiring to integration. |
| **2C Onboarding outbox** | `projects/onboarding/` and the notification types and operations extracted from `db/codemode.rs` | Preserve one transaction for completion and enqueue, delivery scope, ordering, idempotent acknowledgement and restart behavior. Captain reads and acknowledges through the onboarding outbox interface. Generate typed query bindings for the stable outbox queries as part of the extraction. |
| **2D Shared activity** | `db/activity.rs`, activity SQL and generated module, their tests | Move shared activity to `conversations/activity/`. Preserve scope, sequence, tool durations and status, Code Mode parent links, approval projections and subagent grouping. Keep Worker-specific execution records in the Worker module. |
| **2E Plan and Mission permissions** | `db/plan.rs`, `db/mission_permissions.rs`, affected Plan/permission tests | Move the recovery target to a workflow-owned module accessible to its actual callers. Move the Plan fixture setup into test support and permission persistence to the Mission permissions module. Preserve default/inherited approval behavior, missing-row semantics and the wire shape. |
| **2F Startup recovery organization** | `db/mod.rs` recovery body, central recovery SQL and its non-Bash inputs, startup recovery tests | Move coordination into `db/recovery.rs`. Extract feature-owned recover steps for lifecycle and builds, onboarding, assessment, context, scripts and approvals as applicable. Hand back call sites for overlap with 2A–2E. Preserve SQL order, one central batch transaction, startup lock, interruption semantics and no automatic replay. |

**Overlap rule for 2B/2C:** The integration owner removes the onboarding notification block from the old Code Mode source in a shared preparatory commit or applies that deletion during integration. 2B leaves that block alone and 2C supplies the replacement file. **Overlap rule for 2F:** 2F owns the coordinator and supplies feature recovery SQL or small patch hunks. The receiving owner wires those hunks into its moved modules, or the integration owner does so after the move.

For typed queries, preserve SQL inputs as the editable source. Regenerate from the baseline plus seed migration and inspect generated type changes. Keep the recovery SQL that must run together under the caller's transaction, even when its statements now live with different owners.

## Wave 3 · Retire path mounting and consolidate tooling

Parallel packages **3A–3D**. The integration owner coordinates edits to `main.rs`, Mission Build, and any shared test module once all conversions are in place.

| Package | Owns | Completion checks |
| --- | --- | --- |
| **3A Plan, Agents, and Project fixtures** | Those test families and their private fixture seeds | Adopt Wave 1 fixture interface. Keep Plan/Captain selection, project registration, and onboarding coverage. Retire schema installer branches and probes by consumer after testing. |
| **3B Mission and Worker fixtures** | Mission, Build, Specify, Verify, Merge, and Worker test families | Use production modules and schema. Preserve recovery, adjustment, handoff, read-only views, and Merge durability coverage. Replace fixture-only missing-table fallbacks only after their last caller is converted. |
| **3C Conversation, runtime-tool and service fixtures** | Code Mode, context and activity, script, and remaining path-mounted service suites | Migrate fixture creation and remove repeated imports of Host modules. Keep tests for deliberately incomplete or incompatible schemas local to the behavior they exercise. |
| **3D Query generation and documentation** | Host CI query-generation check, generator script/config, development and Host data docs | Use a single checked-in source/output map for local generation and CI verification. Regenerate all registered query sets against a scratch Reylo database. Make verification detect stale, missing or unregistered generated output. Update the documentation for module ownership, startup, fixture setup and commands. |

After integrating 3A–3C, remove the reverse dependency through Mission Build, `db/shared.rs` path mounts, temporary re-exports, and dead schema fragments. Move connection operations into `db/connection.rs`. Check all remaining `sqlite_schema` probes and `PRAGMA user_version` branches individually. Keep the ones enforcing an actual production invariant and remove the ones whose only consumer was a retired fixture. Preserve the Reylo baseline, timestamped seed, and lockfile. A genuine schema change must go through its own reviewed Reylo migration.

## Final verification

1. From the pinned Nix environment, deploy Reylo to a disposable database, run status, regenerate every registered binding and verify a clean generated diff. Launch Host twice on a fresh database. Exercise a populated database from the migration baseline and confirm records and migration history survive. Keep coverage for pre-Reylo refusal and managed schema drift.
2. Run the focused real-Host tests for Linux path handling, a competing SQLite writer, Bash crash recovery, onboarding outbox delivery, Context Inspector queries, and Mission/Worker recovery. Run the former intermittent onboarding case under the same parallel load that produced the failure.
3. Run the following from the repository root. Capture logs and separate environment limits from test failures. Resolve or document any failures with focused reproductions and the affected behavior. A fail-fast run with unexecuted tests cannot satisfy the full suite gate.

   ```sh
   nix develop -c forge fmt --all -- --check
   nix develop .#cargo -c cargo-clippy clippy --locked --workspace --all-targets -- -D warnings
   nix develop -c forge test --fast --locked -p sakti-host
   nix develop -c forge test --fast --locked --workspace
   nix develop -c forge build --locked -p sakti-host
   nix develop -c env SAKTI_SMOKE_HOST_BIN="$PWD/target/debug/sakti-host" scripts/smoke-host.sh
   git diff --check
   ```

4. Review the final dependency direction and file inventory. `db/` contains SQLite infrastructure and the shared startup coordinator. Feature SQL has a discoverable owner. Crash tests use the actual recovery implementation. The existing database opens without resetting it, and chat stream persistence remains ordered through contention and restart.

## Review evidence

- The old test seam is visible in [db module wiring](../../apps/host/src/db/mod.rs) and [Mission Build](../../apps/host/src/missions/build/mod.rs).
- The two Bash receipt recovery implementations are in [production startup](../../apps/host/src/db/mod.rs) and [the fixture installer](../../apps/host/src/db/codemode/bash_output.rs).
- Context reads reach SQL directly from [the HTTP adapter](../../apps/host/src/context_http.rs). Onboarding's notification is written alongside completion in [onboarding](../../apps/host/src/projects/onboarding/mod.rs), with the SQL in [Code Mode persistence](../../apps/host/src/db/codemode.rs).
- Strict Host Clippy, formatting and the three binary migration tests passed at baseline. The full Host run stopped after 137 passes and one failure in `recovery_fences_exact_snapshot_and_never_replays_an_accepted_pi_prompt`. Logs showed a SQLite lock error in [the chat journal publication path](../../apps/host/src/ws/mod.rs). The same case passed in isolation, so the underlying contention cause remains open.
