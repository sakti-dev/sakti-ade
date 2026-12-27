# Verify scan with optional CodeDB

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/codemode/role_grants.blood` | Reuse `verify_scan_tool_names` for a scan-only Verify grant when CodeDB is absent. Preserve existing healthy CodeDB behavior. |
| `apps/host-blood/src/missions/verify/{review,multi_verify,codedb_access}.blood` | Bind the pinned scan runtime when the helper is configured, including without CodeDB. Reflect actual capabilities in the prompt, and preserve tool-free behavior when the helper is absent. |
| `apps/host-blood/src/transport/multi_runtime.blood` | Review tool-runtime selection at both production entry points. Parent will apply transport wiring using the proposed interface. |
| `apps/host/src/toolkits/codemode/roles.rs` | Verify gets the candidate read tools regardless of optional index availability. |

Preserve candidate pins, read-only access, Project selection, turn
identity, timeout and approved checks. Show focused positive cases for
configured and absent scanner and a refusal outside the candidate grant.
Parent adds the Iroh case without the scanner. Do not edit transport or
shared Python fixtures.
