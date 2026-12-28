# Verify Single-Project runtime audit

Audit the Single-Project Verify path against Rust. Read the shared brief
guide and the Verify Code Mode item in MAP.md, then check current code
before using the historical entries in PROGRESS.md.

Start at `apps/host/src/missions/verify/codemode.rs` and trace the
Single-Project review entry point in both hosts. Identify exactly where Blood
selects its runtime, grants read evidence, captures the verdict, and persists
the result. Record source locations and the smallest interfaces that need
changing. Check whether an existing headless Single-Project fixture can
exercise the actual reviewer binding, or describe what its fake ACP needs.
Keep already verified Multi-Project behavior out of the proposed changes.

Return a handoff with source locations, concrete gaps, and acceptance cases.
This is a read-only audit. The integration owner is modifying Multi-Project
core evidence and other workers own Verify skill tools. Skip translator and
build commands for this trace. The integration owner runs headless acceptance.
