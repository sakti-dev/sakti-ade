# Agent catalog and role capabilities

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/agents/configuration_contract.blood` | Implement `Catalog` as `Catalog.ManagedVibe(program: str, cwd: str)`. |
| `apps/host-blood/src/agents/catalog.blood` | Keep the in-place translated `valid_agent_id` grammar, which walks Unicode scalars and accepts only the original ASCII character set. Add the live layer here. |
| `.scratch/blood-rewrite/agent-configuration/typed/{port.blood,translation.json}` | `valid_agent_id` was generated. The in-place version replaces the emitted string-to-byte assignment and temporary names. |
| `apps/host/src/agents/{discovery,validation,store}.rs`, `crates/protocol/src/agent.rs` | Stable IDs, readiness semantics, supported options and errors. |
| `apps/host-blood/src/harnesses/providers/vibe/acp.blood` | Use the actual adapter ID and accepted token/options grammar. No adapter changes in this lane. |

Own `apps/host-blood/src/agents/catalog.blood` and `agents/__test__/catalog_tests.blood`.
Discovery is credential-free. Report the configured managed Vibe entry,
`vibe`, and identify known unsupported providers only if supported by
reference evidence. Check whether the configured executable and working
directory can be used without launching it. Support an absolute command
and a bare command found on PATH. Check the pinned Blood APIs with a small
probe. Role readiness for the managed adapter must match enforced policy
and distinguish an unavailable runtime from authentication unverified.
Report concrete policy limitations to the parent. Stable catalog order
makes the response deterministic.

Validate lengths, nonblank model and option tokens, known options,
availability at execution only, and unsupported runtimes. A well-formed
Vibe model may be accepted even with a static empty model list because the
adapter confirms its model over ACP. Compare with Vibe's actual accepted
options. Caller supplies custom model IDs from storage. First test a
configured fake executable and missing path, then ID grammar and invalid
configuration. No external provider process or credential checks.

Handoff: include the focused checks and results. Say which generated
starter behavior you kept, what took the most iteration, and which
artifact or example would have helped. If there was no suitable generated
body, describe the first runnable check that got you moving.
