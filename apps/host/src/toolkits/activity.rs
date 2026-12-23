//! Records bounded Sakti toolkit activity against an active conversation turn.
use super::Grant;
#[cfg(test)]
use super::Role;
use crate::db::{self, activity::Scope};
#[cfg(test)]
use reylo::sqlx;
use std::sync::Arc;

impl Grant {
    #[cfg(not(test))]
    pub(super) async fn start_activity(self: &Arc<Self>, _name: &str) -> Option<(Scope, u32)> {
        None
    }

    #[cfg(test)]
    pub(super) async fn start_activity(self: &Arc<Self>, name: &str) -> Option<(Scope, u32)> {
        const ACTIVITY_LIMIT: i64 = 65; // DISPLAY_LIMIT + 1
        let scope = match self.role {
            Role::Plan { .. } => Scope::Plan,
            _ => return None,
        };
        let grant = self.clone();
        let name = name.to_owned();
        let saved = db::write_sqlite(
            &grant.root.join("host.sqlite3"),
            db::Policy::Delivery,
            async move |tx| {
                if !grant.current_sqlx(&mut *tx).await? {
                    return Ok(None);
                }
                let started_ms = i64::try_from(grant.started_ms)
                    .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
                let ordinal: Option<i64> = sqlx::query_scalar(
                    "INSERT INTO conversation_tool_calls(scope,turn_id,ordinal,name,started_ms)
                     SELECT ?1,?2,next,?3,?4 FROM (
                         SELECT coalesce(max(ordinal),0)+1 AS next FROM conversation_tool_calls
                         WHERE scope=?1 AND turn_id=?2
                     ) WHERE next<=?5 RETURNING ordinal",
                )
                .bind(scope.key())
                .bind(&grant.operation)
                .bind(&name)
                .bind(started_ms)
                .bind(ACTIVITY_LIMIT)
                .fetch_optional(tx)
                .await?;
                ordinal
                    .map(|v| u32::try_from(v).map_err(|error| sqlx::Error::Decode(Box::new(error))))
                    .transpose()
            },
        )
        .await;
        match saved {
            Ok(ordinal) => ordinal.map(|ordinal| (scope, ordinal)),
            Err(_) => {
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
        let saved = async {
            let mut db =
                db::connect_sqlite(&self.root.join("host.sqlite3"), db::Policy::Delivery).await?;
            db::activity::settle(&mut db, scope, &self.operation, ordinal, failed).await
        }
        .await;
        if saved.is_err() {
            tracing::warn!(event = "conversation_activity_settle_failed");
        }
    }
}
