//! SQLite connection policies and startup recovery.
mod recovery;
pub(crate) use recovery::recover_services;

#[rustfmt::skip]
#[allow(dead_code, reason = "Reylo generates additional query methods")]
#[allow(clippy::clone_on_copy, reason = "Reylo 0.13 clones borrowed query parameters")]
mod recovery_queries;

mod shared;
pub(crate) use shared::{
    Policy, activity, codemode, connect_plan_or_agents, connect_sqlite, conversation_context,
    dispatch_retry, explore_reports, migrate, mission_permissions, onboarding_outbox, plan,
    write_sqlite, write_sqlite_with,
};
