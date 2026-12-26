# Script and package-manager discovery

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/scripts/contract.blood` | Implement `ScriptDiscovery.Manifest`, consuming `WorkspaceRead`. |
| `apps/host-blood/src/toolkits/scripts/discovery.blood` | Keep the validated script-name grammar and typed explicit-manager mapping. |
| `.scratch/blood-rewrite/project-workspace/typed/{port.blood,translation.json}` | `valid_script_name` and `manager_code` translated from Rust discovery. In-place mapping returns Manager rather than raw numbers. |
| `apps/host/src/toolkits/scripts/discovery.rs` | Manifest fields, stable script IDs, package-manager priority and split rules. |

Own `apps/host-blood/src/toolkits/scripts/discovery.blood` and
`toolkits/scripts/__test__/discovery_tests.blood`.
Resolve root package.json through WorkspaceRead, parse a bounded
manifest, sort by stable script ID, and use explicit supported manager
before bun/pnpm/yarn lockfile fallback and npm default. Stable IDs must
be scoped to the Project using the original Host convention. Validate
both members of each two-script group as declared and preserve order.
Surface unsupported explicit manager and unreadable or missing manifest
without launching. A commit-only member can show metadata; resolve
must require a verified live directory. Use the package-manager argv
contract instead of treating display command strings as launch authority.

First test explicit declaration over the lockfile, invalid script names
and script group ordering. Then test resolve refuses a stale script ID
or a commit-only member.

Handoff: report focused checks, what generated behavior you kept, what
took the most iteration, and what example would have helped. If no
translated body was useful, report the first runnable check.
