# Verify core evidence filtering

Extend the in-place `verify_core_evidence_tool` starter in
`apps/host-blood/src/missions/verify/core_evidence.blood`.
Port Rust `VerifyDispatcher::filter_core` from
`apps/host/src/missions/verify/codemode.rs`. Reuse `pe_safe_text` and
`pe_evidence_path` from the Verify namespace. Apply path and output
filtering and return the filtered JSON and the CodeDB text byte charge
as `PinnedEvidenceOutput`. Refuse zero-page responses, unsafe output
and missing index evidence. Add adjacent focused tests for each reply
shape and refusal. Compare the actual pinned scan replies before deciding
how to handle their fields.

Own only the new module and its test. Parent connects the live dispatcher,
budget and verdict prerequisite and runs Iroh. The starter is direct
adaptation because this slice composes JSON filtering and existing policy.
