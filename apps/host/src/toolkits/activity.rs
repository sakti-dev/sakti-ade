//! Records bounded Sakti toolkit activity against an active conversation turn.
use super::Grant;
#[cfg(test)]
use super::Role;
#[cfg(test)]
use crate::db::activity;
use crate::db::{self, activity::Scope};
use std::sync::Arc;

impl Grant {
    #[cfg(not(test))]
    pub(super) async fn start_activity(self: &Arc<Self>, _name: &str) -> Option<(Scope, u32)> {
        None
    }

    #[cfg(test)]
    pub(super) async fn start_activity(self: &Arc<Self>, name: &str) -> Option<(Scope, u32)> {
        let scope = match self.role {
            Role::Plan { .. } => Scope::Plan,
            _ => return None,
        };
        let grant = self.clone();
        let name = name.to_owned();
        let saved = tokio::task::spawn_blocking(move || {
            let mut db = db::open(grant.root.join("host.sqlite3"), db::Policy::Delivery)?;
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let ordinal = if grant.current(&tx)? {
                activity::start(&tx, scope, &grant.operation, &name, grant.started_ms)?
            } else {
                None
            };
            tx.commit()?;
            Ok::<_, rusqlite::Error>(ordinal)
        })
        .await;
        match saved {
            Ok(Ok(ordinal)) => ordinal.map(|ordinal| (scope, ordinal)),
            _ => {
                tracing::warn!(event = "conversation_activity_start_failed");
                None
            }
        }
    }

    pub(super) async fn settle_activity(
        self: &Arc<Self>,
        scope: Scope,
        ordinal: u32,
        failed: bool,
    ) {
        let grant = self.clone();
        let saved = tokio::task::spawn_blocking(move || {
            let db = db::open(grant.root.join("host.sqlite3"), db::Policy::Delivery)?;
            db::activity::settle(&db, scope, &grant.operation, ordinal, failed)
        })
        .await;
        if !matches!(saved, Ok(Ok(()))) {
            tracing::warn!(event = "conversation_activity_settle_failed");
        }
    }
}
