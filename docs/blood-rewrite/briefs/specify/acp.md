# ACP Code Mode bridge

Read the [wave boundaries](README.md#integration-boundaries) and
[ProviderCodeMode contract](../../../../apps/host-blood/src/toolkits/codemode/provider_contract.blood).
Own `apps/host-blood/src/agents/codemode_bridge.blood` and its colocated
tests. Request shared Vibe adapter changes in the handoff.

1. Use fake ACP to discover the current Code Mode grant and send a
   correlated script call. Return a serialized reply under the same
   provider call ID. Start with a fake `Runtime`.
2. Use the [Rust Vibe bridge](../../../../apps/host/src/harnesses/providers/vibe/mod.rs)
   and its [provider fixtures](../../../../apps/host/src/harnesses/providers/vibe/tests/fixtures/)
   to identify the real discovery and call shapes. Feed those shapes
   through the bridge in a local test. Keep provider authentication fake.
3. Build the script with the Host's current grant and existing runtime.
   Exercise unknown bindings, wrong session or stale grant, malformed or
   oversized frames, and timeout/reply cleanup. Verify a forged scope in
   provider input cannot override the active scope.

Hand off the required adapter hooks and a fake-provider exchange the
combined harness can use. Keep the current Onboarding notification
compatible during integration.
