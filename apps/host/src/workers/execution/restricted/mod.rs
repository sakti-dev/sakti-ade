//! Historical permission ledger identity; no executable policy bridge.
use super::WorkerRun;
use sha2::{Digest, Sha256};
#[cfg(test)]
pub(crate) const SCHEMA: &str = include_str!("../../../../tests/fixtures/schema/permissions.sql");

pub(super) fn context(run: &WorkerRun, directory: &str) -> Option<String> {
    let data = serde_json::to_vec(&(
        "sakti.pi.action.v1",
        &run.build,
        &run.attempt,
        &run.operation_id,
        &run.selection,
        run.permission_mode,
        &run.cwd,
        directory,
        &run.checkpoint,
        &run.slice,
    ))
    .ok()?;
    Some(format!("{:x}", Sha256::digest(data)))
}
