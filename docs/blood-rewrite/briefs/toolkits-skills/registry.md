# Versioned managed skill registry

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/skills/contract.blood` | Implement Registry.Sqlite(path: str). |
| `apps/host-blood/src/skills/registry.blood` | Starter contains SKILL_MARKDOWN_LIMIT. |
| `apps/host/src/skills/{mod,store,access}.rs` | Local managed metadata, enablement and typed faults. |
| `apps/host-blood/src/agents/profiles.blood` | Existing operation receipt and immediate transaction pattern. |

Own `registry.blood` and `skills/__test__/registry_tests.blood`. Supply
SKILL_REGISTRY_SQLITE_SCHEMA for a parent-owned migration. Store immutable
Markdown versions with revision metadata, cap body at 32 KiB, validate
bounded names and descriptions, canonical UUID request/skill/Project
IDs and nonempty unique roles. Empty Project scope means global.
Validate scope shape; parent validates operator authority. New skills
start disabled. Preserve enablement on publish. Publish requires the
current revision and writes the next; set_enabled checks the specified
revision. Both operations persist receipts for exact replay and reject
changed payloads using the same ID. Preserve older versions and
deterministic listing. Existing Rust managed_skills rows stay untouched;
include their metadata in list if they can be clearly identified as
read-only metadata without a version. Do not import content by guessing
a disk path. No delivery or Iroh changes.

No useful typed body covers this stateful lane. First test publication,
exact replay and wrong revision, then disable and read an older version
from a reopened database. Report the schema and migration prerequisites.

Handoff: include focused checks and results, what generated behavior
you kept, the slowest iteration, and which example would have helped.
If translation was unsuitable, name the first runnable check.
