//! One post-Specify capability. Never accept IDs, selections, or an authorizing
//! message from tool arguments: they belong to the process-bound Host grant.
use super::{Grant, Harnesses, Role, bind};
use crate::{db, work_slices::adjustment::Access};
use rusqlite::TransactionBehavior;
use sakti_protocol::MissionTurn;
use sakti_runtime_contract::RunPort;
use serde_json::Value;
use std::sync::Arc;

pub(crate) fn build_recovery_port(
    host: &Harnesses,
    turn: &MissionTurn,
    access: crate::builds::recovery::Access,
    wake: Arc<tokio::sync::Notify>,
) -> RunPort {
    bind(
        host,
        &turn.turn_id,
        turn.selection.clone(),
        Role::BuildRecovery { access, wake },
    )
}

pub(crate) fn adjustment_port(host: &Harnesses, turn: &MissionTurn, access: Access) -> RunPort {
    bind(
        host,
        &turn.turn_id,
        turn.selection.clone(),
        Role::Adjustment(access),
    )
}

impl Grant {
    pub(super) async fn retry_preparation(self: &Arc<Self>) -> Option<Value> {
        let grant = self.clone();
        tokio::task::spawn_blocking(move || {
            let Role::BuildRecovery { access, wake } = &grant.role else {
                return Ok::<_, rusqlite::Error>(None);
            };
            let mut c = db::open(grant.root.join("host.sqlite3"), db::Policy::Delivery)?;
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if !grant.current(&tx)? {
                return Ok(None);
            }
            let receipt = access.retry(&tx)?;
            tx.commit()?;
            wake.notify_one();
            Ok(Some(receipt))
        })
        .await
        .ok()?
        .ok()?
    }
    pub(super) async fn apply_adjustment(self: &Arc<Self>, args: &Value) -> Option<Value> {
        let grant = self.clone();
        let args = args.clone();
        tokio::task::spawn_blocking(move || {
            let Role::Adjustment(access) = &grant.role else {
                return Ok::<_, rusqlite::Error>(None);
            };
            let mut c = db::open(grant.root.join("host.sqlite3"), db::Policy::Delivery)?;
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if !grant.current(&tx)? {
                return Ok(None);
            }
            let receipt = access.submit(&tx, &args)?;
            tx.commit()?;
            Ok(Some(receipt))
        })
        .await
        .ok()?
        .ok()?
    }
}
