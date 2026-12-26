# Blood Host Release Candidate

Base: `bdd76b47`. Use the [worker guidance](../README.md) and
[AGENTS.md](../../../../AGENTS.md). Shared checkout. Parent owns shared
Iroh dispatch, migrations, integration, and public E2E. Before running
any build or test, check for an active build. Only one build/test process
at a time in the checkout. Use Forge in the pinned Nix shell for Rust
and at most two build and test jobs. Direct Cargo build/test/check is
prohibited. Leave work in place. Use disposable data and fake ACP.
Keep Client work out of this wave.

| Lane | Brief |
| --- | --- |
| Toolkits and approved Skills | [toolkits.md](toolkits.md) |
| Restricted Worker and recovery | [workers.md](workers.md) |
| Direct and relay transport | [connectivity.md](connectivity.md) |
| Packaged cutover and restore | [cutover.md](cutover.md) |

## Shared contracts

- Workflow selections retain stable skill IDs per Project and role.
  Approval freezes the selected revision for that Project/role.
  A missing required revision is an explicit failure. The pin and
  role/Project scope are independent of optional skill discovery.
- Delivery uses the existing Build, Claim, permission-mode and generation
  contracts. A one-Project graph follows the same persisted authority and
  permission lifecycle as a multi-Project graph. An older single-Project
  Build is resumed or rejected explicitly. It must never launch twice.
- The two existing Iroh ALPNs and JSON payloads stay compatible. Allowlist
  checks use the authenticated peer ID before dispatch. Report reachable
  direct and configured relay addresses separately. Clients use their last
  applied sequence after reconnect.
- Rust-to-Blood adoption preserves existing identifiers and Git evidence.
  Backup restore targets a fresh disposable root and uses matching saved
  database and Git state. An unsupported inherited Build stops with a
  specific outcome instead of starting a replacement silently. In-place
  handback of Blood-written data to Rust is outside this restore slice.

## Typed translation

Ran `python3 .agents/skills/blood-anything/scripts/ba.py translate .scratch/blood-rewrite/host-release-candidate/rules.rs .scratch/blood-rewrite/host-release-candidate/typed --rustc`
with the pinned Forge-backed driver. Two generated bodies, zero blocked,
zero driver diagnostics. Generated package passed `blood check`. No
runtime comparisons ran. See `.scratch/blood-rewrite/host-release-candidate/typed/port.blood`
and `translation.json`. Transport and cutover lanes use the existing native
Iroh and Reylo seams. Their behavior depends on processes, network and
on-disk state, so there is no additional Blood translation candidate.

## Parent acceptance

Use the packaged Blood Host, fake ACP, disposable Git checkouts and a
Rust-written active Mission snapshot. Verify approved skills, ongoing
activity over direct and relay transport, an interrupted restricted
Worker, fresh approval and Resume All, and exactly one final Git effect
through Done. Restore the pre-cutover snapshot separately and prove Rust
can reopen it and operate the original Mission. Record independent
results for fresh and adopted data. If an actual second machine is
unavailable, report the isolated-network result as such.

In the handoff report files, focused commands and results, parent wiring
needed, translation reuse, and the concrete obstacle that cost the most
iteration. Call out any parity that remains.
