# Skills end to end

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/skills/source_contract.blood` | Keep InstallSkillSource, ReadPinnedSkill and the adapted valid_skill_slug rule. Test slug punctuation, length and reserved name. |
| `.scratch/blood-rewrite/host-capabilities/typed/port.blood` | valid_skill_slug emitted. In-place starter combines its two ASCII scans. |
| `apps/host/src/skills/{installer,inventory,local,store}.rs` | Reference source identity, installation limits, disk inventory and enablement. |
| `apps/host/src/toolkits/skill_reader.rs` | Reference supporting-file reads and bounds. |
| `apps/host-blood/src/skills/__test__/delivery_tests.blood` | Existing fake authority and version-pinning example. |

Own Blood skills, skills_wire and role-specific Plan, Specify and Onboarding glue.
Reuse Registry and Delivery; existing Worker calls with only skill_id keep working.
Publish local and Project inventory entries and catalog installations as immutable
revisions. Preserve stable IDs and enablement when adopting installed Rust skills
from the existing Host data directory; missing content must remain unavailable
without making startup fail. Keep adoption replay-safe. Supporting files are
relative to a pinned skill root. Refuse symlinks and traversal; use Rust limits.
Use a trusted configured catalog or a temporary fixture, and separate package
acquisition from validation. Never execute package scripts. Keep Git checkout or
filesystem operations behind narrow services. Installation starts at
POST /v1/skills/managed/install with the shared DTO. Use existing Registry
response types. Send required DDL to parent; do not edit Reylo. No iroh.blood
edits. First focused tests: idempotent install/adoption and exact pinned read
after modifying the source. Report exact role wiring and any parity remaining.
