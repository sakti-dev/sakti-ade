---
id: 01-velomark-solid-v2
status: done
blocked_by: []
spec: ../spec.md
---

# Velomark Submodule & SolidJS v2 Migration

## Goal

Add `https://github.com/sakti-dev/velomark.git` as a git submodule at `vendor/velomark`, wire `vendor/velomark/packages/*` into `pnpm-workspace.yaml`, and migrate `@velomark/core` to SolidJS v2 (`solid-js@2.0.4`).

## Acceptance Criteria

- `vendor/velomark` is added as a git submodule and resolved via `pnpm-workspace.yaml`.
- `@velomark/core` replaces SolidJS 1.x APIs (`splitProps`, `onMount`, 1-arg `createEffect`, `Context.Provider`, `<For>`/`<Show>`/`solid-js/store` incompatibilities) with SolidJS v2 equivalents.
- `vitest` + `@solidjs/testing-library` test renders `<Velomark>` with streaming markdown, code, math, and mermaid blocks without reactivity errors.
- `vp run -r typecheck` and `vp run -r test` pass.
