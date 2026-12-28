# Verify skill discovery declarations

The Verify skill reader is implemented in `apps/host-blood/src/skills/verify_reader.blood`.
Add the `skill.read` and `skill.list` declarations to the existing Verify
starter in `apps/host-blood/src/toolkits/codemode/verify_documents.blood`.
Match the Rust Verify descriptors in `apps/host/src/missions/verify/codemode.rs`
and associated prompts. Cover the schemas and grant filtering using the
existing discovery test patterns. Own only declarations and related tests.
The parent owns the live grant, dispatch and verification.
