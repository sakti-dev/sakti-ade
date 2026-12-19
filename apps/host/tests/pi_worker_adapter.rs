//! Real WorkerPort and pump with controlled managed locator, RPC peer and linked Git trees.
#![allow(dead_code, unused_imports)]
#[path = "../src/agents/mod.rs"]
mod agents;
#[path = "../src/harnesses/mod.rs"]
mod base_harnesses;
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[path = "../src/harnesses/providers/pi/tests/worker/codedb.rs"]
mod codedb_tests;
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
mod mission_diff_fixtures;
#[path = "../src/missions/diffs/mod.rs"]
mod mission_diffs;
#[path = "../src/harnesses/providers/pi/worker/mod.rs"]
mod pi;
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

include!("../src/harnesses/providers/pi/tests/worker.rs");
