# Host Bootstrap & Local Cutover

Base `3c9adaa9`. Read [shared worker guidance](../README.md) and AGENTS.md.
Four lanes share the checkout and own disjoint files. The coordinator owns
`apps/host-blood/iroh/src/main.rs`, integration, and all end-to-end tests.
Use Forge for Rust checks and builds, with at most two build and test jobs.
Run checks in isolated scratch if another worker is compiling in the
checkout. Use the pinned environment. Report reuse, checks and friction.

| Lane | Brief |
| --- | --- |
| Storage root and process ownership | [Startup](startup.md) |
| Database bootstrap and upgrade | [Database](database.md) |
| Persistent local endpoint identity | [Iroh](iroh.md) |
| Packaged Host and helper | [Packaging](packaging.md) |

## Shared interfaces

The shared filenames are declared in `apps/host-blood/iroh/src/bootstrap_contract.rs`.

- Source entry point: `sakti-iroh-spike LIB --serve --data-dir DIR`.
  Packaged entry point: `sakti-host-blood --data-dir DIR`. Development
  probe, smoke, and explicit-DB fixtures keep their existing entry points.
- Prepared directory contains `host.sqlite3`, `host.lock`, and
  `iroh-identity`. Hold the same directory lock as the Rust Host through
  schema preparation, startup, and shutdown. The startup contract for a
  client is the existing newline-terminated `host_started` JSON event
  on stdout, with `endpoint_id` and a current loopback `address`.
- Startup order: acquire directory guard, prepare database, configure Blood
  runtime, load or create endpoint identity, bind, recover services, publish
  startup. The coordinator owns these calls and shutdown ordering.
- Production data-dir mode uses the same database for Project, Plan and
  delivery. No external process is required to prime that database.
- No remote transport or pairing in this wave. The client gets the current
  loopback address from startup each time and uses its saved cursor to
  reconnect. Key serialization and endpoint binding use Iroh's public APIs.
- End-to-end target: fresh packaged Host serves a two-Project Mission through
  Done, then keeps identity and receipts after restart. Repeat database adoption
  with a disposable supported Rust snapshot and test rollback on a backup.
  The coordinator runs this with fake ACP and the packaged Psychoscript helper.

## Typed translation

The coordinator ran `ba.py translate .scratch/blood-rewrite/host-bootstrap/admission.rs .scratch/blood-rewrite/host-bootstrap/typed --rustc`
with the Forge-backed adapter. The input projects the Rust condition in
`apps/host/src/db/migrate.rs::prepare` for rejecting populated databases
without Reylo metadata. The typed report and generated source are in
`.scratch/blood-rewrite/host-bootstrap/typed/{translation.json,port.blood}`.
The adapted Blood function belongs in `apps/host-blood/src/bootstrap/admission.blood`.
The generated predicate has no filesystem or database effects. Use it as
the Blood parity reference for the four admission states. Actual Reylo
change tracking, filesystem ownership, endpoint and Nix packaging are
effectful Rust/Nix work. Reuse their existing implementation seams.

The typed driver emitted one body, zero blocked functions, and zero
translation diagnostics. Runtime comparison remains pending.
