# Toolkits & Managed Skills

Use the [worker guidance](../README.md) and [AGENTS.md](../../../../AGENTS.md).
Keep transport hooks, shared manifests, migrations and end-to-end testing
with the parent. Coordinate focused Blood builds in this shared checkout.
Rust checks use Forge in the pinned shell and at most two build/test jobs.
No Client edits or live accounts.

| Lane | Brief |
| --- | --- |
| Role tool grants | [Grants](grants.md) |
| Project-scoped script tool | [Scripts](scripts.md) |
| Versioned local skill registry | [Registry](registry.md) |
| Pinned skill delivery and receipts | [Delivery](delivery.md) |

The first slice serves locally supplied Markdown through managed skill
IDs. Use a typed publish request with content and expected revision.
No external downloader, archives, shell hooks, or file paths are part
of the publication contract. Retain the existing Rust managed catalog
as metadata when present. Store new revisioned entries in additive
tables so existing Rust metadata continues to be readable.

The parent wires the trusted binding to the Worker runner. Roles without
an integrated trusted binding keep their existing tool sets. Use a
generation fence on resumed/retried Workers. Code Mode reads the same
hosts/attempts regardless of provider input. Restricted Worker execution
does not gain script lifecycle control.

## Typed translation

Source base `c3816471`. The parent ran the Forge-backed
`ba.py translate .scratch/blood-rewrite/toolkits-skills/rules.rs .scratch/blood-rewrite/toolkits-skills/typed --rustc`.
The driver produced three bodies, zero blocked, and zero diagnostics.
The generated package and in-place contracts passed `blood check`. No
runtime differential samples were run. See the actual `typed/port.blood`
and `typed/translation.json`. The bodies project single-Project
Worker checks and script actions from Rust toolkits admission and the
24-entry bound from `toolkits/skill_reader.rs`. SQLite transactions,
generation fencing and wire integration remain handwritten.

## Parent acceptance

Drive a two-Project delivery with fake ACP over Iroh and real
Psychoscript. The scenario publishes and enables a skill through the
public registry, then checks scope, revision pinning, script cleanup,
and the durable receipt after reopening the database. The focused
Blood tests exercise stale-generation rejection.

```sh
nix develop -c python3 apps/host-blood/tests/plan_to_delivery.py --toolkits \
  target/debug/sakti-host target/debug/sakti-iroh-spike \
  apps/host-blood/target/libhost_blood.so
```
