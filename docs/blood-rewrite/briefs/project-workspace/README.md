# Project & Mission Workspace

Expose Project checkout and Mission member views over Iroh. Use the same
checked workspace reader for file listing, UTF-8 preview, and bounded Git
changes. Read Mission commits from the integrated Build pins; read a live
onboarding or Worker tree only when its identity and membership are proven.
The canonical multi-Project delivery path stores an integrated tip, so a
read must never create or move a worktree just to show that tip.

Discover package scripts for each accessible scope. An explicit run uses a
verified live directory and a named manifest entry. The Host runs a fixed
package-manager argv and owns the process. Keep admission, discovery,
journal, and lifecycle in Blood. The parent owns the process-lifetime
adapter and user-facing routes. A commit-only Mission member can display
its scripts and reports worktree_not_ready until a live execution tree
exists. Do not redirect them to the registered Project checkout.

Read [shared worker guidance](../README.md) and [AGENTS.md](../../../../AGENTS.md).
Coordinate focused builds and tests in the shared checkout. Use Forge for
Rust in the pinned Nix shell with at most two build and two test jobs.
Keep UI, package manifests, Reylo migrations, and entry-point wiring with
the integration owner.

| Lane | Brief |
| --- | --- |
| Project identity, files and Git reader | [Project views](project.md) |
| Mission and Worker workspace projections | [Mission views](mission.md) |
| Manifest and script-group discovery | [Script discovery](discovery.md) |
| Run lifecycle, durable logs and recovery | [Managed runs](runs.md) |

## Typed translation

From source base `95a7bdf2`, the parent ran the Forge-backed
`ba.py translate .scratch/blood-rewrite/project-workspace/rules.rs .scratch/blood-rewrite/project-workspace/typed --rustc`.
The typed driver generated three bodies and reported zero blocked bodies
or diagnostics. The generated package passed `blood check`. No differential
runtime samples were run. Inspect `typed/{port.blood,translation.json}`.
The target modules have adapted path-hex, script-name, and explicit
package-manager rules. Stateful Git, SQLite and process lifecycle were
inspected for behavior and need manual implementation.

## Parent acceptance

Use separate Iroh processes and disposable Git repositories. Drive a
two-Project Mission to a committed tip, inspect its files and Git changes
and compare them with the registered checkout while it has local edits.
Use fixture scripts to verify list/start/restart/stop, retained output,
and reopen after restart. Assert Restart reaps the previous process before
launching and a commit-only Mission view cannot start a script in the
registered checkout. No real provider accounts.
