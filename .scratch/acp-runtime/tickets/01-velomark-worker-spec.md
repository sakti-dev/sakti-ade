Implement ticket 01-velomark-solid-v2: add `https://github.com/sakti-dev/velomark.git` as a git submodule at `vendor/velomark`, wire `vendor/velomark/packages/*` into `pnpm-workspace.yaml`, and migrate `@velomark/core` to SolidJS v2 (`solid-js@2.0.4`).

Requirements:
1. Add git submodule at `vendor/velomark` pointing to `https://github.com/sakti-dev/velomark.git` (or if already present locally at `/home/eekrain/CODE/velomark`, ensure `.gitmodules` points to `https://github.com/sakti-dev/velomark.git`).
2. Add `"vendor/velomark/packages/*"` to `pnpm-workspace.yaml` and run `pnpm install`.
3. Update `vendor/velomark/packages/core/package.json` to target `solid-js` `^2.0.0` (matching `2.0.4` in this repo).
4. Migrate `@velomark/core` from SolidJS 1.x APIs to SolidJS 2.x:
   - Replace `splitProps` (`code-block/body.tsx`, `code-block/index.tsx`, `code-block/container.tsx`) with `omitProps` / `pickProps` or destructuring.
   - Replace `onMount` (`table/copy-dropdown.tsx`, `table/download-dropdown.tsx`, `table/fullscreen-button.tsx`, `mermaid/pan-zoom.tsx`, `lib/hooks/use-deferred-render.ts`) with `createEffect` / `onSettled`.
   - Replace `<Context.Provider value={...}>` (`velomark-context.tsx`, `block-context.tsx`, `code-block/index.tsx`) with `<Context value={...}>`.
   - Update 1-arg `createEffect(...)` calls to SolidJS v2 2-arg `createEffect(compute, effect)` where needed.
   - Verify `<For>`, `<Show>`, and `solid-js/store` (`createStore`, `reconcile`, `unwrap`) work in SolidJS 2.0.4.
5. Add/run a `vitest` + `@solidjs/testing-library` test in `apps/desktop` (or `vendor/velomark/packages/core`) that renders `<Velomark>` with streaming markdown, code, math, and mermaid blocks without SolidJS v2 reactivity errors.
6. Run `vp run -r typecheck` and `vp run -r test` and report exact results.

Placement: this machine (local), the user named it.
