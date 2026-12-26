# Pinned skill delivery

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/skills/contract.blood` | Implement Delivery.Sqlite(path: str) with Registry and ToolkitAuthority. |
| `apps/host-blood/src/skills/delivery.blood` | Use the pinned typed catalog_page_limit helper. |
| `.scratch/blood-rewrite/toolkits-skills/typed/{port.blood,translation.json}` | catalog_page_limit preserves the Rust page cap. |
| `apps/host/src/toolkits/skill_reader.rs`, `apps/host/src/skills/access.rs` | Bounded catalog metadata and checks at the read boundary. |

Own `delivery.blood` and `skills/__test__/delivery_tests.blood`.
Provide SKILL_DELIVERY_SQLITE_SCHEMA for the parent. Filter enabled,
versioned skill entries by role and scope. For project-restricted
skills require all bound Project IDs to be allowed and at least one
Project. Select up to 24 in deterministic order. Prepare atomically
pins one selection per Mission/attempt/generation, even when empty;
repeated prepare reads the original manifest. Validate caller binding
against ToolkitAuthority before changing delivery state. Later reads
must use exact Registry.version, never the live head; reject an
ungranted skill or stale generation. Treat disable as applying to new
grants. Receipts identify successful reads, deduplicate repeats and
contain no private file path. Read-only receipt lookup on the service
accepts trusted historical bindings from the parent. Avoid private
worker schema dependencies; use fake services for first checks.
Expose `read_skill_tool(scope: RunScope, args_json: str) -> ToolReply`
that strictly accepts `{skill_id}` and calls Delivery.read.

First test a fake catalog with one matching and one foreign skill, then
publish a new version and prove a repeated prepare/read stays pinned.
Refuse stale generation and assert receipt replay.

Handoff: include focused checks and results, what generated behavior
you kept, the slowest iteration, and which example would have helped.
If translation was unsuitable, name the first runnable check.
