# 01: CodeDB Binary Provisioner, PATH Composition & Electron Bundling

**What to build:** Ensure `codedb` is available out of the box in packaged Electron builds and kept up to date in `~/.sakti/tools/bin/codedb` without shadowing a user's own `codedb` on `PATH`.

**Blocked by:** None (can start immediately)

**Status:** ready-for-agent

- [ ] Add `packages/server/src/codedb/codedb-manifest.json` pinning a verified `codedb` release tag and `packages/server/src/codedb/codedb-bundle.ts` implementing `resolveCodedbBinary()`, `seedManagedCodedb()`, `keepCodedbCurrent()`, `maybeCheckCodedbSoon()`, and `composedCodedbPath()`.
- [ ] Seed `~/.sakti/tools/bin/codedb` from `process.resourcesPath/bin/codedb` when missing or older, and run a debounced background GitHub release updater (`checksums.sha256` SHA-256 verification + `codedb --version` execution gate + atomic staging/rename, disabled when `SAKTI_CODEDB_AUTO_INSTALL=0`).
- [ ] Wire `keepCodedbCurrent()` into `@sakti-code/server` runtime startup (`runtime.ts`), `maybeCheckCodedbSoon()` into session start (`chat-hub.ts`), and `composedCodedbPath()` (appending `~/.sakti/tools/bin` **last**) into harness spawn environments (`harness-registry.ts`).
- [ ] Add `apps/desktop/scripts/fetch-codedb.mjs` and wire `extraResources` in `apps/desktop/electron-builder.yml` + `apps/desktop/package.json` `package` script (gitignoring staged binaries in `apps/desktop/resources/bin/`).
- [ ] Unit-test version comparison, SHA-256 checksum rejection, `--version` gate failure cleanup, `PATH` precedence (user binary beats managed binary), and `SAKTI_CODEDB_AUTO_INSTALL=0` in `packages/server/src/codedb/__tests__/codedb-bundle.test.ts` (offline fixtures, no live GitHub calls).
- [ ] `pnpm typecheck` and `pnpm --filter @sakti-code/server test` pass.
