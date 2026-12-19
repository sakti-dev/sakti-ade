//! Worker runtime contract, execution engine, attempt views, conversation, and advisory recovery.
//! Applying results to a Mission belongs to `missions`.

pub(crate) mod attempt_details;
pub(crate) mod chat;
pub(crate) mod codemode;
#[allow(
    dead_code,
    reason = "Shared across independently applied Worker patches"
)]
pub(crate) mod contract;
pub(crate) mod execution;
pub(crate) mod recovery;
