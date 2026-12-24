//! Reserve a Code Mode Leader graph turn when Build worktrees become ready, and
//! accept a launch only when it matches the orchestration approval on record.
use super::{Error, freeze, selection, sequential};
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::{OrchestrationMode, SliceHandoff};
use serde_json::{Value, json};

pub(crate) async fn reserve(tx: &mut SqliteConnection, mid: &str, bid: &str) -> sqlx::Result<()> {
    sqlx::query("INSERT OR IGNORE INTO slice_generations(build_id,operation_id,state)
       SELECT b.build_id,?3,'planning' FROM build_authorizations b
       JOIN mission_delivery_gate g USING(build_id,mission_id) WHERE b.mission_id=?1 AND b.build_id=?2 AND b.state='ready'
       AND b.revision=g.approved_revision AND b.revision=g.spec_revision")
        .bind(mid)
        .bind(bid)
        .bind(uuid::Uuid::new_v4().to_string())
        .execute(tx)
        .await?;
    Ok(())
}

/// What a completed Leader graph turn may persist.
enum Plan {
    Accepted {
        graph: String,
        handoffs: Vec<SliceHandoff>,
        freeze: Vec<freeze::Receipt>,
    },
    Rejected(&'static str),
}

/// When the launch projection is checked.
///
/// The tool call runs outside the settlement transaction and may run Git to
/// prove the Contract Freeze commit. Settlement only re-reads the receipt it
/// already stored, because the turn-settlement write holds the SQLite lock.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Tool,
    Settle,
}

/// Canonical launch projection.
///
/// A Mission with an orchestration approval can only launch the approved plan:
/// identifiers, Projects, agents and edges come from the approval, and the
/// payload supplies per-Worker detail. A Mission without one keeps the
/// pre-orchestration graph contract for historical receipts.
async fn plan(
    db: &mut SqliteConnection,
    mission: &str,
    launch: &Value,
    stage: Stage,
) -> sqlx::Result<Plan> {
    let approved = match selection::approved(&mut *db, mission).await {
        Ok(approved) => approved,
        Err(_) => return Ok(Plan::Rejected("orchestration_selection_stale")),
    };
    let Some(selection) = approved else {
        let graph =
            json!({ "slices": launch.get("slices").cloned().unwrap_or(Value::Null) }).to_string();
        return Ok(if super::graph::parse(&graph, |_| true).is_some() {
            Plan::Accepted {
                graph,
                handoffs: Vec::new(),
                freeze: Vec::new(),
            }
        } else {
            Plan::Rejected("invalid_graph")
        });
    };
    let references = match selection::references(&mut *db, mission, selection.revision).await {
        Ok(references) => references,
        Err(_) => return Ok(Plan::Rejected("orchestration_invalid")),
    };
    let projected = if selection.mode == OrchestrationMode::Seq {
        sequential::launch(db, mission, &selection, launch, &references).await
    } else {
        selection::launch(&selection, launch, &references)
    };
    let (slices, handoffs) = match projected {
        Ok(projected) => projected,
        Err(Error::Code(code)) => return Ok(Plan::Rejected(code)),
        Err(_) => return Ok(Plan::Rejected("orchestration_invalid")),
    };
    if selection.mode == OrchestrationMode::Max {
        let checked = if stage == Stage::Tool {
            freeze::checked(&mut *db, mission, &selection).await
        } else {
            freeze::stored_checked(&mut *db, mission, &selection).await
        };
        match checked {
            Ok(receipts) => {
                let graph = selection::graph(&slices);
                return Ok(if super::graph::parse(&graph, |_| true).is_some() {
                    Plan::Accepted {
                        graph,
                        handoffs,
                        freeze: receipts,
                    }
                } else {
                    Plan::Rejected("invalid_graph")
                });
            }
            Err(Error::Code(code)) => return Ok(Plan::Rejected(code)),
            Err(_) => return Ok(Plan::Rejected("orchestration_invalid")),
        }
    }
    let graph = selection::graph(&slices);
    if super::graph::parse(&graph, |_| true).is_some() {
        Ok(Plan::Accepted {
            graph,
            handoffs,
            freeze: Vec::new(),
        })
    } else {
        Ok(Plan::Rejected("invalid_graph"))
    }
}

/// In-turn launch validation for the Leader tool.
///
/// `settle` persists an accepted graph after the turn; this returns the same
/// canonical graph, or a stable rejection code, while the tool call can still
/// report it to the model without ending the turn.
#[allow(
    dead_code,
    reason = "The Leader launch binding validates before the turn settles"
)]
pub(crate) async fn authorize(
    db: &mut SqliteConnection,
    mission: &str,
    launch: &Value,
) -> Result<Value, &'static str> {
    match plan(&mut *db, mission, launch, Stage::Tool).await {
        Ok(Plan::Accepted {
            graph,
            freeze: receipts,
            ..
        }) => {
            // Persist the checked freeze with the authorized plan before the
            // turn can settle, so dispatch never has to trust a re-derivation.
            freeze::record(&mut *db, mission, &receipts)
                .await
                .map_err(|error| match error {
                    Error::Code(code) => code,
                    _ => "store_unavailable",
                })?;
            serde_json::from_str(&graph).map_err(|_| "invalid_graph")
        }
        Ok(Plan::Rejected(code)) => Err(code),
        Err(_) => Err("store_unavailable"),
    }
}

async fn reject(db: &mut SqliteConnection, turn: &str, code: &str) -> sqlx::Result<()> {
    // The stored column only distinguishes graph, planning and Project faults.
    // The tool call already reported the precise rejection code to the model.
    let code = match code {
        "graph_invalid" | "project_unavailable" => code,
        _ => "planning_failed",
    };
    sqlx::query(
        "UPDATE slice_generations SET state='failed',error_code=?2
         WHERE operation_id=?1 AND state='planning'
           AND NOT EXISTS(SELECT 1 FROM specify_turns t
                          WHERE t.turn_id=?1 AND t.error='host_interrupted')",
    )
    .bind(turn)
    .bind(code)
    .execute(&mut *db)
    .await?;
    Ok(())
}

pub(crate) async fn settle(
    db: &mut SqliteConnection,
    turn: &str,
    success: bool,
    launch: Option<&Value>,
) -> sqlx::Result<()> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT build_id,mission_id FROM slice_generations JOIN build_authorizations USING(build_id)
         WHERE operation_id=? AND slice_generations.state='planning'",
    ).bind(turn).fetch_optional(&mut *db).await?;
    let Some((build, mission)) = row else {
        return Ok(());
    };
    let current = sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM mission_delivery_gate g JOIN build_authorizations b USING(build_id,mission_id)
        LEFT JOIN lifecycle_state s USING(build_id) WHERE b.build_id=?1 AND b.mission_id=?2 AND b.revision=g.approved_revision AND b.revision=g.spec_revision AND b.state='ready'
        AND coalesce(s.phase,'build')='build' AND coalesce(s.resume_required,0)=0 AND s.review_id IS NULL AND s.blocker IS NULL)")
        .bind(&build).bind(&mission).fetch_one(&mut *db).await?;
    let accepted = match (success, current, launch) {
        (true, true, Some(launch)) => Some(plan(&mut *db, &mission, launch, Stage::Settle).await?),
        _ => None,
    };
    match accepted {
        Some(Plan::Accepted {
            graph,
            handoffs,
            freeze: _,
        }) => {
            sqlx::query("UPDATE slice_generations SET state='ready',graph=? WHERE operation_id=? AND state='planning'")
                .bind(graph).bind(turn).execute(&mut *db).await?;
            // Durable instruction set for Verify repairs, Worker replacement and
            // restart; the launch itself is never re-derived from a transcript.
            selection::record_handoffs(&mut *db, &build, &handoffs).await?;
            if let Some(launch) = launch {
                sqlx::query("UPDATE specify_operations SET payload=json_set(payload,'$.launch',json(?1)) WHERE kind='turn' AND result_key=?2 AND mission_id=?3")
                    .bind(launch.to_string()).bind(turn).bind(&mission).execute(&mut *db).await?;
            }
        }
        Some(Plan::Rejected(code)) => reject(&mut *db, turn, code).await?,
        None => {
            sqlx::query(
                "UPDATE slice_generations
                 SET state=CASE WHEN t.error='host_interrupted' THEN 'interrupted' ELSE 'failed' END,
                     error_code=CASE WHEN t.error='host_interrupted' THEN 'host_interrupted' ELSE 'planning_failed' END
                 FROM specify_turns t
                 WHERE operation_id=?1 AND t.turn_id=?1 AND slice_generations.state='planning'",
            ).bind(turn).execute(&mut *db).await?;
        }
    }
    Ok(())
}
