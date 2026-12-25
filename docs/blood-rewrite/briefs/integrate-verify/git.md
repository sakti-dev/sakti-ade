# Publish a Worker result

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/integration/contract.blood` | Implement `Git` in `git.blood` as `Git.Host`. |
| `apps/host-blood/src/projects/onboarding/{review,worktree}.blood` | Reuse safe Git helpers where public. Follow the existing argument, output, environment and time limits. |
| `apps/host/src/missions/integration/git.rs` | Reference for verifying checkout, frozen base, result and conflict behavior. |
| `.scratch/blood-rewrite/integrate-verify/mission-diff/translation.json` | Collection and Git calls are TODOs. No translated body is needed. |

Own only `integration/git.blood` and its colocated tests. Read
[the wave scope](README.md). Take the Project path from `projects.Store`.
Validate UUID and commit inputs. Use the saved patch to build a commit
against the exact base with a private index and bounded Git commands. Publish
to `refs/heads/sakti/blood-missions/<build_id>` with an expected-old CAS.
The existing branch tip is acceptable only when it matches this exact
attempt's result. A deterministic commit (fixed author/time, attempt ID
in message) lets replay after a crash recompute and validate the same OID.
Return the published OID and registered checkout path for Host-only reads
of immutable Git objects. Return conflict or worktree changed on mismatches.
Keep the registered checkout, its index, and the Worker worktree intact.

First test: publish a Worker patch that adds a file, read it with Git at the
returned commit, repeat and see the same OID, confirm neither checkout nor
target branch moved. Add a divergent-ref refusal assertion. The integration
owner runs the focused Blood test. Do not edit contracts or shared files.
