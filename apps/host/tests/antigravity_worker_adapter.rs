//! Standalone antigravity Worker at the actual port boundary.
#![allow(dead_code, unused_imports)]
#[path = "../src/harnesses/providers/antigravity/worker/mod.rs"]
mod adapter;
#[path = "../src/agents/mod.rs"]
mod agents;
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[path = "worker_full_access_fixtures/mod.rs"]
mod harnesses;
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
mod mission_diff_fixtures;
#[path = "../src/missions/diffs/mod.rs"]
mod mission_diffs;
#[path = "../src/plan/mod.rs"]
mod plan;
#[path = "../src/projects/mod.rs"]
mod projects;
#[path = "../src/missions/work_slices/mod.rs"]
mod work_slices;
mod worker_credential_fixtures;
#[path = "../src/harnesses/credentials/mod.rs"]
mod worker_credentials;
#[path = "../src/workers/execution/mod.rs"]
mod worker_execution;
mod worker_execution_fixtures;
#[path = "../src/workers/contract/mod.rs"]
mod worker_runtime_contract;

include!("../src/harnesses/providers/antigravity/tests/worker.rs");
