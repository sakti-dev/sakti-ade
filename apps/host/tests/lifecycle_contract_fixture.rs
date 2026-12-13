//! Executable checks for the frozen Dot handoff fixture and boundary.
#[allow(
    dead_code,
    reason = "Fixture exercises only the published cross-task types"
)]
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;

// Keep this Cargo target; the suite and fixture live with the contract.
include!("../src/missions/contract/tests.rs");
