### Plan all three previews from the same deliverables

Map Build step IDs to ordered deliverable IDs in modes.coverage.seq, modes.coverage.dag, and modes.coverage.max. Include every saved deliverable exactly once in each map. Verify has no coverage entry. In each step list prerequisites first. Across steps, prerequisites come from earlier Sequential todos or ancestor steps in a parallel graph.

Example deliverables:

- shared-builder produces a minimal compiling builder.
- captain-migration and verify-migration each require shared-builder.
- managed-build requires both migrations to pass their acceptance checks.

The same approved specification can yield these previews:

- Sequential. One fresh Builder gets ordered todos for shared-builder, captain-migration, verify-migration, and managed-build. Independent Verify follows the Builder.
- DAG. A Captain slice can deliver shared-builder and captain-migration. Verify Migration then depends on that slice. Managed Build waits for both migrations. A dedicated builder slice is also valid if the regular DAG benefits from it.
- Max Parallel. A Freeze step can provide shared-builder and let both migrations start after Freeze. Managed Build still waits for both migrations and final Verify follows the integrated Build. Name the dependency replaced and explain what the reviewed check proves. If the Freeze cannot provide a usable implementation or unlocks no earlier work, explain the tradeoff and preserve actual dependencies.

For previews with the step IDs below, send this coverage object. The keys are step IDs. The array entries are saved deliverable IDs.

```json
{
  "seq": {
    "builder-core": ["shared-builder"],
    "captain": ["captain-migration"],
    "verify-migrate": ["verify-migration"],
    "managed": ["managed-build"]
  },
  "dag": {
    "captain": ["shared-builder", "captain-migration"],
    "verify-migrate": ["verify-migration"],
    "managed": ["managed-build"]
  },
  "max": {
    "freeze": ["shared-builder"],
    "captain": ["captain-migration"],
    "verify-migrate": ["verify-migration"],
    "managed": ["managed-build"]
  }
}
```

Check provider.list for exact runnable agent configurations. Submit only the saved revision. If the Host rejects a mapping, use the returned mode, step, and prerequisite to correct the preview and retry. If a readiness blocker requires a reviewed check, use api("specify.propose"), update the check and wait for the new saved revision.
