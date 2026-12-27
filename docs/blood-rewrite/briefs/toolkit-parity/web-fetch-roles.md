# Web fetch role coverage

Use `apps/host/src/toolkits/codemode/roles.rs` and the Rust grant construction
as the authority. The capability excludes Verify, Assessment, and Subagent
General. Check the actual grant for each turn before adding a callable tool.

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/web_fetch.blood` | Reuse the bounded helper, argument parser and result encoder. |
| `apps/host-blood/src/transport/role_web_fetch_runtime.blood` | Bind the existing `host_blood.RoleWebFetchRuntime(program, db, kind)` with the matching durable scope. It uses the same script ID for readback ownership. |
| `apps/host-blood/src/transport/plan_exploration_runtime.blood` | Captain lane. Add `web_fetch` to the live Plan exploration grant when the helper is configured, and use `.Plan` so overflow belongs to the canonical Captain conversation. |
| `apps/host-blood/src/missions/specify/run.blood` | Audit the granted catalog and provider calls for normal Specify and build Leader separately. Recovery advisory turns have a different tool boundary. |
| `apps/host-blood/src/transport/onboarding_wire.blood` and `apps/host-blood/src/projects/onboarding/session.blood` | Onboarding still needs a request/reply provider loop. Its legacy script path returns a boolean to the Host, and the `ProviderCall` branch fails the turn. Port the Host-issued grant, call ledger and reply path before advertising `web_fetch`. |

Use a disposable fixture helper and fake ACP to check ordinary fetch,
overflow readback, cancellation, and refusal outside the role grant.
Captain and Leader lanes own their runtime files and focused tests.
Keep recovery advisory, Verify, Assessment, and General subagent grants
unchanged. The integration owner runs compilation and headless E2E.
The Rust path is mostly grant and runtime wiring. A typed translation
does not replace the live Blood grant or the overflow transaction.
