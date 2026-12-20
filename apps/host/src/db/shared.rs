//! SQLite setup shared by the Host and standalone service test crates.
//! The caller owns the blocking boundary, transactions, retries and error mapping.
use rusqlite::{Connection, Error, ErrorCode, OpenFlags, Result, Transaction, TransactionBehavior};
use std::{path::Path, time::Duration};

#[path = "activity.rs"]
#[allow(
    dead_code,
    reason = "Standalone test binaries mount only the services they exercise"
)]
pub(crate) mod activity;
#[path = "codemode.rs"]
#[allow(
    dead_code,
    reason = "Wave 1 persistence layer; wired by Wave 2-4 services"
)]
pub(crate) mod codemode;
#[path = "conversation_context.rs"]
#[cfg_attr(
    test,
    allow(
        dead_code,
        reason = "Standalone test binaries mount only the services they exercise"
    )
)]
pub(crate) mod conversation_context;
#[path = "mission_permissions.rs"]
pub(crate) mod mission_permissions;
#[path = "plan.rs"]
pub(crate) mod plan;

pub(crate) const CURRENT_VERSION: u32 = 15;

pub(crate) fn contended(error: &Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

#[allow(
    dead_code,
    reason = "Standalone service tests mount different write paths"
)]
pub(crate) fn begin_immediate(db: &Connection) -> Result<Transaction<'_>> {
    let begin = || Transaction::new_unchecked(db, TransactionBehavior::Immediate);
    match begin() {
        Err(error) if contended(&error) => begin(),
        result => result,
    }
}

/// Preserve the existing distinctions between service handles. In particular,
/// an absent busy timeout or foreign-key pragma means "leave the default alone".
#[derive(Clone, Copy)]
pub(crate) enum Policy {
    PlanStartup,
    ServiceStartup,
    ProjectLookup,
    Preparation,
    PlanOrAgents,
    ApprovalOrLifecycle,
    Delivery,
    Merge,
    Worker,
    ChatRead,
    Observation,
}

pub(crate) fn open(file: impl AsRef<Path>, policy: Policy) -> Result<Connection> {
    use Policy::*;

    let db = match policy {
        PlanStartup | ServiceStartup | ProjectLookup | Preparation => Connection::open(file)?,
        Observation | ChatRead => {
            Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?
        }
        PlanOrAgents | ApprovalOrLifecycle | Delivery | Merge | Worker => {
            Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_WRITE)?
        }
    };
    let timeout = match policy {
        PlanStartup | PlanOrAgents | ProjectLookup => None,
        ServiceStartup | Preparation | ApprovalOrLifecycle => Some(5),
        Delivery | Merge => Some(3),
        Worker | ChatRead | Observation => Some(2),
    };
    if let Some(seconds) = timeout {
        db.busy_timeout(Duration::from_secs(seconds))?;
    }
    if !matches!(policy, ProjectLookup | Preparation | Observation) {
        db.pragma_update(None, "foreign_keys", true)?;
    }
    if matches!(policy, Merge) {
        db.pragma_update(None, "synchronous", "FULL")?;
    }
    Ok(db)
}
