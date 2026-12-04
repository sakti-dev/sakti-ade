---
id: 01-velomark-solid-v2-audit
label: wayfinder:research
status: open
blocked_by: []
---

# Velomark SolidJS v2 Migration Audit

## Question

What in `/home/eekrain/CODE/velomark` (packages `@velomark/core`, `@velomark/code`, `@velomark/math`, `@velomark/mermaid`) uses SolidJS 1.x APIs that break in SolidJS 2.x (`solid-js@2.0.4`, e.g., `splitProps`, `onMount`, `createEffect` signature, `Context.Provider`, `Show`/`For` changes), and what is the cleanest way to wire it as a git submodule at `vendor/velomark`?
