# MAP 1. Toolkit and Code Mode

Own the remaining implementation for this checklist. Read MAP,
PROGRESS, TOOLKIT-PARITY, and the shared briefs guide before changing
code. Preserve already verified behavior and use the current Rust
dispatchers as the contract.

Start with the Build Leader's production bindings in
`apps/host-blood/src/missions/specify/leader_tools.blood` and
`live_leader_runtime.blood`. Compare capability admission and discovery
against the Rust `missions/specify/bindings.rs` phase and turn source gates.
In particular, inspect orchestration launch and freeze, Build preparation
retry, work-slice adjustment and rework, and Verify evidence requests.
Use the existing Build, adjustment, Verify and scheduler contracts where
they provide the required behavior. Coordinate missing producers with
the parent and the MAP 2 and 3 workers. Each tool needs a declaration,
authority check, live dispatcher, result shape and durable effect as
applicable. Follow up on other concrete Toolkit gaps in MAP.

The parent owns Specification preview and `specify.submit`, all test
execution and fixes after handoff. Coordinate any changes to
`missions/specify/run.blood`, shared transport or Build/Verify/recovery
persistence. Report exact Rust and Blood paths and remaining gaps.
