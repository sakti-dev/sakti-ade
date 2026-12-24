//! SQLite setup shared by the Host and standalone service test crates.
//! The caller owns transactions, retries and error mapping.
use reylo::sqlx::{
    self, Connection as _,
    sqlite::{SqliteConnectOptions, SqliteConnection},
};
use std::{path::Path, time::Duration};

#[path = "../conversations/activity/mod.rs"]
#[allow(
    dead_code,
    reason = "Standalone test binaries mount only the services they exercise"
)]
pub(crate) mod activity;
#[path = "../toolkits/codemode/store/mod.rs"]
#[allow(
    dead_code,
    reason = "Standalone test binaries mount only the services they exercise"
)]
pub(crate) mod codemode;
#[path = "../conversations/context/mod.rs"]
#[cfg_attr(
    test,
    allow(
        dead_code,
        reason = "Standalone test binaries mount only the services they exercise"
    )
)]
pub(crate) mod conversation_context;
#[path = "dispatch_retry.rs"]
#[allow(
    dead_code,
    reason = "Standalone test binaries mount only the services they exercise"
)]
pub(crate) mod dispatch_retry;
#[path = "../missions/explore_reports.rs"]
#[cfg_attr(
    test,
    allow(dead_code, reason = "Standalone fixtures mount individual services")
)]
pub(crate) mod explore_reports;
#[path = "migrate.rs"]
#[cfg_attr(
    test,
    allow(dead_code, reason = "Only the Host and Plan mount database startup")
)]
pub(crate) mod migrate;
#[path = "../missions/permissions.rs"]
pub(crate) mod mission_permissions;
#[path = "../projects/onboarding/outbox.rs"]
#[cfg_attr(
    test,
    allow(
        dead_code,
        reason = "Standalone service fixtures mount the shared stores"
    )
)]
pub(crate) mod onboarding_outbox;
#[path = "../plan/persistence.rs"]
pub(crate) mod plan;

/// Connection policy for service-specific write durability, contention and read-only access.
#[derive(Clone, Copy)]
pub(crate) enum Policy {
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

#[cfg_attr(
    test,
    allow(dead_code, reason = "Standalone test binaries mount individual stores")
)]
pub(crate) async fn connect_plan_or_agents(file: &Path) -> sqlx::Result<SqliteConnection> {
    connect_sqlite(file, Policy::PlanOrAgents).await
}

#[cfg_attr(
    test,
    allow(dead_code, reason = "Standalone test binaries mount individual stores")
)]
pub(crate) async fn connect_sqlite(file: &Path, policy: Policy) -> sqlx::Result<SqliteConnection> {
    use Policy::*;

    let mut options = SqliteConnectOptions::new()
        .filename(file)
        .create_if_missing(matches!(
            policy,
            ServiceStartup | ProjectLookup | Preparation
        ))
        .read_only(matches!(policy, ChatRead | Observation))
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(policy.timeout_seconds()));
    if matches!(policy, Merge) {
        options = options.synchronous(reylo::sqlx::sqlite::SqliteSynchronous::Full);
    }
    SqliteConnection::connect_with(&options).await
}

/// Retry admission only. Once the action starts, its result belongs to that transaction.
#[cfg_attr(
    test,
    allow(dead_code, reason = "Standalone fixtures mount individual stores")
)]
pub(crate) async fn write_sqlite<T>(
    file: &Path,
    policy: Policy,
    action: impl AsyncFnOnce(&mut SqliteConnection) -> sqlx::Result<T>,
) -> sqlx::Result<T> {
    write_sqlite_with(file, policy, action).await
}

pub(crate) async fn write_sqlite_with<T, E: From<sqlx::Error>>(
    file: &Path,
    policy: Policy,
    action: impl AsyncFnOnce(&mut SqliteConnection) -> std::result::Result<T, E>,
) -> std::result::Result<T, E> {
    let mut retried = false;
    loop {
        let mut db = connect_sqlite(file, policy).await?;
        match db.begin_with("BEGIN IMMEDIATE").await {
            Ok(mut tx) => {
                let value = action(&mut tx).await?;
                tx.commit().await?;
                return Ok(value);
            }
            Err(error)
                if !retried
                    && error
                        .as_database_error()
                        .and_then(|e| e.code())
                        .and_then(|code| code.parse::<i32>().ok())
                        .is_some_and(|code| matches!(code & 0xff, 5 | 6)) =>
            {
                retried = true;
            }
            Err(error) => return Err(error.into()),
        }
    }
}

impl Policy {
    fn timeout_seconds(self) -> u64 {
        match self {
            Self::PlanOrAgents
            | Self::ProjectLookup
            | Self::ServiceStartup
            | Self::Preparation
            | Self::ApprovalOrLifecycle => 5,
            Self::Delivery | Self::Merge => 3,
            Self::Worker | Self::ChatRead | Self::Observation => 2,
        }
    }
}
