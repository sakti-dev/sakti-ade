# 0008 Sakti Code Mode and Disposable QuickJS Sandbox Helper

**Accepted** on 2026-12-19.

Every Sakti agent role (Captain, Project Onboarding, Mission Leader, Build Worker, Verify, and Subagents) executes workspace, search, edit, shell, subagent, and workflow Transition Gate operations exclusively through one Host-owned tool (`sakti_codemode`), backed by a single Host Tool Binding registry and dynamic `api(...)` discovery. Overlapping provider-native workspace and workflow tools are disabled on every runtime, while optional additive non-workspace native tools (such as Codex `web_search`) are governed by a declarative Host config and hard-disabled in Verify and Explore Subagents.

JavaScript execution runs inside a disposable Linux helper binary (`sakti-codemode-helper`) linking `rquickjs` (bundled QuickJS-NG, default allocator) rather than in-process inside `sakti-host`. One fresh helper and VM run per script invocation under `sakti-host`'s owned systemd scope and process-tree reaper, communicating with `sakti-host` over bounded stdin/stdout JSON frames. Keeping the C JS engine out of the Host process isolates crashes, memory pressure, and runaway loops, lets the Host kill and reap stalled or timed-out scripts deterministically, and keeps all filesystem, Git, Permission Mode, and Transition Gate authority strictly inside `sakti-host`.

See the [product model](../architecture/product-model.md), [QuickJS sandbox research](../research/rust-quickjs-sandbox.md), and [provider transport audit](../research/provider-codemode-transport.md).
