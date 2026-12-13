//! Serialization coverage for the boundary shared by independently run Dot tasks.
#[allow(dead_code, reason = "Standalone test of the cross-task wire format")]
#[path = "../src/worker_runtime_contract.rs"]
mod worker_runtime_contract;

// Keep this Cargo target; the suite and fixture live with the contract.
include!("../src/worker_runtime_contract/tests.rs");
