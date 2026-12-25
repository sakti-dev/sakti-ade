# Psychoscript helper

The pinned helper sources and build command live in
[apps/host-blood/psychoscript-helper](../../../../../apps/host-blood/psychoscript-helper/)
and the [Blood Host README](../../../../../apps/host-blood/README.md#onboarding-over-iroh).
The helper builds in a separate Blood workspace because the upstream
runtime exports the `ps` namespace and uses a workspace-local regex package.
The Host exchanges newline-delimited JSON with the helper.
