# Sakti Code — Agent Instructions

## Project Overview

Sakti Code is a desktop coding agent built from scratch with **Electron** and **SolidJS v2**, replacing the earlier `/home/eekrain/CODE/sakti-code` implementation.

## Authoritative References

- **Product Truth**: [PRODUCT.md](PRODUCT.md)
- **Domain Glossary**: [GLOSSARY.md](GLOSSARY.md)
- **Design System**: [DESIGN.md](DESIGN.md)
- **Approved UI Prototype**: [prototype/index.html](prototype/index.html)
- **Session Handoff & Next Steps**: [.agents/references/HANDOFF.md](.agents/references/HANDOFF.md)

## Core Architecture Rules

- **Stack**: Electron + SolidJS v2 (latest 2.x) + Effect v4 (supervised in-process HTTP/WS server) + SQLite (`better-sqlite3` WAL + Drizzle) + ACP harnesses (`vibe-acp`, `antigravity`).
- **Submodules**: `vendor/velomark` (SolidJS v2-migrated markdown renderer) wired via `pnpm-workspace.yaml`.
- **ADRs**: See [docs/adr/0001-ade-owned-sqlite-history.md](docs/adr/0001-ade-owned-sqlite-history.md) (ADE-owned history), [docs/adr/0002-effect-server-websocket.md](docs/adr/0002-effect-server-websocket.md) (Effect WS server), and read [docs/adr/0003-profile-sync-and-harness-handoff.md](docs/adr/0003-profile-sync-and-harness-handoff.md) when modifying harnesses, Profiles, ACP sessions, handoff summaries, or timeline dividers.
- **Toolchain**: Use **Vite+ (`vp`)** with `pnpm` (`vp check`, `vp check --fix`, `pnpm typecheck`, `pnpm build`, `pnpm test` via root [vite.config.ts](vite.config.ts) `run.cache` and [apps/desktop/vite.config.ts](apps/desktop/vite.config.ts) `dependsOn`); keep `vite@*` pinned to `@voidzero-dev/vite-plus-core@8.4.0` in [pnpm-workspace.yaml](pnpm-workspace.yaml) instead of Turborepo.
- **HTTP & Dev CORS**: Electron dev serves the renderer on `http://localhost:5173` against `@sakti-code/server` on `127.0.0.1:<ephemeral>`. Whenever adding HTTP methods or headers in `packages/server/src/server/chat-server.ts`, include them in `OPTIONS` preflight `Access-Control-Allow-Methods` / `Access-Control-Allow-Headers` (`PUT`/`DELETE` mutations fail preflight silently otherwise).
- **Folder Structure (DDD)**: Organize app code by domain (`src/domains/<domain>/` with colocated `components/`, `stores/`, `lib/`, and `__tests__/`), keeping cross-domain primitives in `src/shared/`.
- **Imports**: Use the `~/` tsconfig path alias (`~/domains/...`, `~/shared/...`) for cross-domain and `src/shared/` imports; use relative paths only for adjacent/same-domain files when closer.
- **Testing**: Colocate tests in `__tests__/` directories right next to the code they test (e.g., `src/__tests__/app.test.tsx`, `src/domains/<domain>/__tests__/*.test.ts(x)`).
- **Visual Verification**: Use `orca-cli` (embedded browser) or `orca-computer-use` (native Electron window) to inspect and verify UI/CSS changes directly instead of guessing.
- **ui-sdk**: Before using `ui-sdk`, follow the `ui-sdk` skill if it's installed, and read `node_modules/@ui-sdk/solid/docs/llms.txt`. To build a new component, also search `node_modules/@ui-sdk/solid/docs/core.md` by heading, and read `rendering.md` next to it.

## Code Exploration (`codedb`)

When `codedb` is available (via `codedb` MCP tools or `codedb` CLI in a worktree), prefer it over broad `rg`/directory scans to save tokens and surface exact couplings:
- **`codedb_context` / `codedb context <task>`**: First move for task orientation; pass `semantic: "local"` (or `--local`) to keep retrieval 100% offline.
- **`codedb_explain` / `codedb explain <symbol>`**: Definition + all call sites in one call before changing any symbol, enum, or DTO.
- **`codedb_callpath` / `codedb callpath <from> <to>`**: Trace how execution reaches a callee.
- **`codedb_list_dir` / `codedb deps <file>`**: Fast gitignored tree listing and import/blast-radius checks.

## Orchestration Routing Rules

When acting as the coordinator in Orca:

1. Always use the Orca orchestration skill (`orca-ide skills get orchestration --full` if needed).
2. Use `orca-ide` instead of `orca` for CLI commands on Linux.
3. When spawning worker agents via `orca-ide orchestration worker-start`, ALWAYS pass `--agent mistral-vibe` unless explicitly instructed otherwise.
4. Scope each worker task to an isolated git worktree with clear file boundaries and acceptance criteria.
5. Review the worker's diff (`worker-read`) and release the worker (`worker-release`) before merging.

- **UI Craft Bar**: Cursor and Linear—dark-first (`#141416` / `#1b1b1e` / `#18181b`), hairline `#27272c` borders, zero decorative clutter.
- **Navigation Model**:
  - **Projects** sit in a centered horizontal dock at the bottom of the left sidebar (Zen Browser style).
  - **Plan (`main`)** is pinned at the top of the left sidebar; **Missions** (git worktrees) sit below it, with **Archived** pinned above the project dock.
  - **Center Tab Bar** lives in the `40px` top header with Chrome-style tabs; **Chat** is always the pinned, non-closable first tab, and extra tabs are scoped per active context (Plan or Mission worktree).
  - **Right Inspector** has **Files** and **Context** (supporting both **Standard Memory** and **Observational Memory**).

# Ultracite Code Standards

This project uses **Ultracite**, a zero-config preset that enforces strict code quality standards through automated formatting and linting.

## Quick Reference

- **Format code**: `pnpm exec ultracite fix`
- **Check for issues**: `pnpm exec ultracite check`
- **Diagnose setup**: `pnpm exec ultracite doctor`

Oxlint + Oxfmt (the underlying engine) provides robust linting and formatting. Most issues are automatically fixable.

---

## Core Principles

Write code that is **accessible, performant, type-safe, and maintainable**. Focus on clarity and explicit intent over brevity.

### Type Safety & Explicitness

- Use explicit types for function parameters and return values when they enhance clarity
- Prefer `unknown` over `any` when the type is genuinely unknown
- Use const assertions (`as const`) for immutable values and literal types
- Leverage TypeScript's type narrowing instead of type assertions
- Use meaningful variable names instead of magic numbers - extract constants with descriptive names

### Modern JavaScript/TypeScript

- Write functions as arrow functions assigned to `const`, and define them above where they're used
- Prefer `for...of` loops over `.forEach()` and indexed `for` loops
- Use optional chaining (`?.`) and nullish coalescing (`??`) for safer property access
- Prefer template literals over string concatenation
- Use destructuring for object and array assignments
- Use `const` by default, `let` only when reassignment is needed, never `var`

### Async & Promises

- Always `await` promises in async functions - don't forget to use the return value
- Use `async/await` syntax instead of promise chains for better readability
- Handle errors appropriately in async code with try-catch blocks
- Don't use async functions as Promise executors

### React & JSX

- Use function components over class components
- Call hooks at the top level only, never conditionally
- When a hook dependency rule fires, first check whether the effect is needed, and whether adding the dependency changes when it runs
- Use the `key` prop for elements in iterables (prefer unique IDs over array indices)
- Nest children between opening and closing tags instead of passing as props
- Don't define components inside other components
- In JSX, work out a multi-way condition in a variable or helper above the `return`, not in a chain of ternaries

### Accessibility

- Use semantic HTML first; add ARIA only when no native element fits
- Provide meaningful alt text for images
- Use proper heading hierarchy
- Add labels for form inputs
- Make anything clickable a `<button>` or a link, so it works from the keyboard; don't add key handlers to a `<div>`
- Use semantic elements (`<button>`, `<nav>`, etc.) instead of divs with roles

### Error Handling & Debugging

- Remove `console.log`, `debugger`, and `alert` statements from production code
- Throw `Error` objects with descriptive messages, not strings or other values
- Use `try-catch` blocks meaningfully - don't catch errors just to rethrow them
- Prefer early returns over nested conditionals for error cases

### Code Organization

- Keep functions focused and under reasonable cognitive complexity limits
- Extract complex conditions into well-named boolean variables
- Use early returns to reduce nesting, and put braces around every `if` body, including a one-line guard
- Use a single ternary for a choice between two values. For three or more outcomes, use early returns or a lookup; never nest ternaries
- Group related code together and separate concerns
- Avoid import cycles; move shared code into a module both sides import
- Don't leave TODO or FIXME comments in new code. For an existing one, do the task, delete it if it's done, or leave it; never reword it to get past the linter

### Security

- Add `rel="noopener noreferrer"` when using `target="_blank"` on links
- Avoid `dangerouslySetInnerHTML` unless absolutely necessary
- Don't use `eval()` or assign directly to `document.cookie`
- Validate and sanitize user input

### Performance

- Avoid spread syntax in accumulators within loops
- Use top-level regex literals instead of creating them in loops, unless the regex has the `g` or `y` flag (a shared one keeps its position between calls)
- Avoid barrel files (index files that only re-export other modules) inside an app; a package's entry point is fine
- Use proper image components (e.g., Next.js `<Image>`) over `<img>` tags

### Framework-Specific Guidance

**Next.js:**

- Use Next.js `<Image>` component for images
- Use `next/head` or App Router metadata API for head elements
- Use Server Components for async data fetching instead of async Client Components

**React 19+:**

- Use ref as a prop instead of `React.forwardRef`

**Solid/Svelte/Vue/Qwik:**

- Use `class` and `for` attributes (not `className` or `htmlFor`)

---

## Testing

- Write assertions inside `it()` or `test()` blocks
- Avoid done callbacks in async tests - use async/await instead
- Don't use `.only` or `.skip` in committed code
- Keep test suites reasonably flat - avoid excessive `describe` nesting

## When Oxlint + Oxfmt Can't Help

Oxlint + Oxfmt will catch most mechanical issues automatically. Focus your attention on:

1. **Business logic correctness** - Oxlint + Oxfmt can't validate your algorithms
2. **Meaningful naming** - Use descriptive names for functions, variables, and types
3. **Architecture decisions** - Component structure, data flow, and API design
4. **Edge cases** - Handle boundary conditions and error states
5. **User experience** - Accessibility, performance, and usability considerations
6. **Documentation** - Add comments for complex logic, but prefer self-documenting code

---

Most formatting and common issues are automatically fixed by Oxlint + Oxfmt. Run `pnpm exec ultracite fix` before committing to ensure compliance.
