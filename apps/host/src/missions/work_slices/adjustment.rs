//! Human-turn-scoped Build intervention. All journal/graph changes use the same
//! immediate writer as reservations, Worker completion, integration and Verify.
use std::collections::{BTreeMap, BTreeSet};

use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::{Mission, MissionTurn};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    graph::Declaration,
    store::{self, Lookup, Snapshot},
    toolkit,
};

const INSTALLED_QUERY: &str = "SELECT EXISTS(SELECT 1 FROM sqlite_schema
         WHERE type='table' AND name='leader_adjustments')";
const PENDING_QUERY: &str =
    "SELECT EXISTS(SELECT 1 FROM leader_adjustments WHERE build_id=? AND state!='applied')";
const HELD_QUERY: &str = "SELECT f.slice_id FROM leader_adjustment_fences f
         JOIN leader_adjustments j USING(turn_id)
         WHERE j.build_id=? AND j.state IN ('holding','stale')";
const GATE_QUERY: &str = "SELECT h.build_id,h.revision,h.phase,h.round,s.version,h.review_id
         FROM leader_adjustment_messages h
         JOIN mission_delivery_gate g USING(build_id,mission_id)
         JOIN build_authorizations b USING(build_id,mission_id)
         JOIN lifecycle_state s USING(build_id)
         WHERE h.turn_id=?1 AND b.state='ready' AND b.revision=h.revision
           AND g.spec_revision=h.revision AND g.approved_revision=h.revision
           AND s.phase=h.phase AND s.round=h.round AND s.review_id IS h.review_id
           AND s.version=coalesce(?2,h.version) AND s.resume_required=0 AND s.blocker IS NULL";
const GATE_REVIEW_BLOCKED_QUERY: &str =
    "SELECT NOT EXISTS(SELECT 1 FROM lifecycle_reviews
                               WHERE build_id=?1 AND review_id=?2 AND round=?3
                                 AND json_extract(verdict_json,'$.verdict')='passed')
                 OR EXISTS(SELECT 1 FROM lifecycle_merged_projects WHERE build_id=?1)
                 OR EXISTS(SELECT 1 FROM mission_merge_operations WHERE build_id=?1
                           AND state IN ('queued','running','recovering'))
                 OR EXISTS(SELECT 1 FROM mission_merge_steps JOIN mission_merge_operations USING(operation_id)
                           WHERE build_id=?1 AND mission_merge_steps.state IN ('merging','repairing','uncertain'))";
const CURRENT_QUERY: &str = "SELECT EXISTS(SELECT 1 FROM leader_adjustment_messages h
             JOIN mission_approvals a USING(mission_id,conversation_id)
             JOIN specify_turns t USING(turn_id,mission_id,request_id)
             JOIN specify_operations o USING(mission_id,request_id)
             WHERE h.mission_id=?1 AND h.conversation_id=?2 AND h.turn_id=?3 AND h.request_id=?4
               AND t.prompt=?5 AND t.selection=?6
               AND t.revision_at_submit=h.revision AND h.revision=?7
               AND o.kind='turn' AND o.result_key=t.turn_id
               AND t.state='running' AND t.cancel_requested=0)";
const RECEIPT_QUERY: &str =
    "SELECT arguments,state,published_round FROM leader_adjustments WHERE turn_id=?";
const JOURNAL_QUERY: &str =
    "INSERT INTO leader_adjustments(turn_id,build_id,arguments,bindings,expected_version,state)
         VALUES(?,?,?,?,?,?)";
const BUDGET_QUERY: &str = "SELECT start_round,allowance FROM verify_windows WHERE build_id=?";
const VALID_PROJECT_QUERY: &str =
    "SELECT EXISTS(SELECT 1 FROM build_members WHERE build_id=?1 AND project_id=?2 AND state='ready')
               AND NOT EXISTS(SELECT 1 FROM lifecycle_merged_projects WHERE build_id=?1 AND project_id=?2)";
const REQUEST_STOP_CONTROL: &str = "UPDATE worker_control SET intent='cancel' WHERE attempt_id=?1
           AND EXISTS(SELECT 1 FROM lifecycle_worker_attempts WHERE attempt_id=?1
                      AND state IN ('starting','running','pausing'))";
const REQUEST_STOP_PAUSING: &str =
    "UPDATE lifecycle_worker_attempts SET state='pausing' WHERE attempt_id=?
           AND state IN ('starting','running','pausing')";
const REQUEST_STOP_CANCEL: &str =
    "UPDATE lifecycle_worker_attempts SET state='cancelled',version=version+1,error_code='user_cancelled'
         WHERE attempt_id=? AND state IN ('prepared','paused','interrupted','waiting_permission')";
const INTERRUPT_REVIEW_QUERY: &str =
    "UPDATE verify_runs SET state='interrupted',error_code='stale_state',
           dispatch=CASE state WHEN 'running' THEN 'dispatched' ELSE 'not_dispatched' END
         WHERE review_id=? AND state IN ('queued','running')";
const ADVANCE_QUERY: &str =
    "SELECT j.turn_id,h.mission_id,j.expected_version,j.arguments,j.bindings
           FROM leader_adjustments j JOIN leader_adjustment_messages h USING(turn_id,build_id)
           JOIN lifecycle_state s USING(build_id)
          WHERE j.state='holding' AND s.resume_required=0 ORDER BY j.rowid";
const UNSETTLED_LEASES_QUERY: &str =
    "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts WHERE build_id=?1
                         AND state IN ('starting','running','pausing'))
             OR EXISTS(SELECT 1 FROM worker_runs r JOIN lifecycle_worker_attempts w USING(attempt_id)
                         WHERE w.build_id=?1 AND r.reaped=0)
             OR EXISTS(SELECT 1 FROM wi_operations WHERE build_id=?1
                         AND state IN ('checking','applying','recovering'))
             OR EXISTS(SELECT 1 FROM slice_attempts WHERE build_id=?1 AND state='preparing')";
const PUBLISH_LIFECYCLE_QUERY: &str =
    "UPDATE lifecycle_state SET phase='build',round=?,version=version+1,review_id=NULL
          WHERE build_id=? AND phase=? AND round=? AND version=? AND review_id IS ?
            AND resume_required=0 AND blocker IS NULL AND version<9223372036854775807";
const PUBLISH_ADJUSTMENT_QUERY: &str =
    "UPDATE leader_adjustments SET state='applied',published_round=?
         WHERE turn_id=? AND build_id=? AND state='holding' AND expected_version=?";

fn to_u64(v: i64) -> sqlx::Result<u64> {
    u64::try_from(v).map_err(|_| store::invalid_query())
}

fn to_i64(v: u64) -> sqlx::Result<i64> {
    i64::try_from(v).map_err(|_| store::invalid_query())
}

pub(crate) async fn installed_sqlx(db: &mut SqliteConnection) -> sqlx::Result<bool> {
    sqlx::query_scalar::<_, bool>(INSTALLED_QUERY)
        .fetch_one(&mut *db)
        .await
}

pub(crate) async fn pending_sqlx(db: &mut SqliteConnection, build: &str) -> sqlx::Result<bool> {
    Ok(installed_sqlx(db).await?
        && sqlx::query_scalar::<_, bool>(PENDING_QUERY)
            .bind(build)
            .fetch_one(&mut *db)
            .await?)
}

pub(crate) async fn held_sqlx(
    db: &mut SqliteConnection,
    build: &str,
) -> sqlx::Result<BTreeSet<String>> {
    if !installed_sqlx(db).await? {
        return Ok(BTreeSet::new());
    }
    let ids: Vec<String> = sqlx::query_scalar(HELD_QUERY)
        .bind(build)
        .fetch_all(&mut *db)
        .await?;
    Ok(ids.into_iter().collect())
}

#[derive(Clone, PartialEq, Eq)]
struct Gate {
    build: String,
    revision: u32,
    phase: String,
    round: u32,
    version: u64,
    review: Option<String>,
}

async fn gate_sqlx(
    db: &mut SqliteConnection,
    turn: &str,
    version: Option<u64>,
) -> sqlx::Result<Option<Gate>> {
    let version = version.map(to_i64).transpose()?;
    let row: Option<(String, u32, String, u32, i64, Option<String>)> = sqlx::query_as(GATE_QUERY)
        .bind(turn)
        .bind(version)
        .fetch_optional(&mut *db)
        .await?;
    let gate = match row {
        Some((build, revision, phase, round, version, review)) => Some(Gate {
            build,
            revision,
            phase,
            round,
            version: to_u64(version)?,
            review,
        }),
        None => None,
    };
    if let Some(gate) = &gate
        && gate.phase == "in_review"
        && sqlx::query_scalar::<_, bool>(GATE_REVIEW_BLOCKED_QUERY)
            .bind(&gate.build)
            .bind(&gate.review)
            .bind(gate.round)
            .fetch_one(&mut *db)
            .await?
    {
        return Ok(None);
    }
    Ok(gate)
}

pub(crate) struct Access {
    mission: String,
    conversation: String,
    turn: String,
    request: String,
    original: String,
    gate: Gate,
    graph: BTreeMap<String, Bound>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bound {
    declaration: Declaration,
    reservation: Option<String>,
    attempt: Option<String>,
    version: Option<u64>,
    integrated: bool,
}

async fn bounds_sqlx(
    db: &mut SqliteConnection,
    graph: &Snapshot,
) -> sqlx::Result<BTreeMap<String, Bound>> {
    let mut map = BTreeMap::new();
    for s in graph.slices.iter().filter(|s| !s.retired) {
        let o = toolkit::observe_sqlx(db, &graph.build_id, s).await?;
        map.insert(
            s.declaration.id.clone(),
            Bound {
                declaration: s.slice(),
                reservation: s.attempt.as_ref().map(|a| a.attempt_id.clone()),
                attempt: o.attempt,
                version: o.version,
                integrated: o.integrated,
            },
        );
    }
    Ok(map)
}

#[allow(dead_code, reason = "Retained for future callers")]
pub(crate) async fn capture_sqlx(
    db: &mut SqliteConnection,
    mission: &Mission,
    turn: &MissionTurn,
) -> sqlx::Result<Option<Access>> {
    let Some(request) = &turn.request_id else {
        return Ok(None);
    };
    let Some(gate) = gate_sqlx(db, &turn.turn_id, None).await? else {
        return Ok(None);
    };
    let Lookup::Found(graph) = store::lookup_sqlx(db, &mission.mission_id).await? else {
        return Ok(None);
    };
    if graph.build_id != gate.build
        || graph.graph_state != "ready"
        || pending_sqlx(db, &gate.build).await?
    {
        return Ok(None);
    }
    Ok(Some(Access {
        mission: mission.mission_id.clone(),
        conversation: mission.conversation_id.clone(),
        turn: turn.turn_id.clone(),
        request: request.clone(),
        original: turn.user_text.clone(),
        gate,
        graph: bounds_sqlx(db, &graph).await?,
    }))
}

impl Access {
    // After application even an exact retry must still be inside this live
    // authorizing turn. Do not re-evaluate the old gate before reading a receipt.
    #[allow(dead_code, reason = "Retained for future callers")]
    pub(crate) async fn current_sqlx(
        &self,
        db: &mut SqliteConnection,
        selection: &str,
    ) -> sqlx::Result<bool> {
        sqlx::query_scalar::<_, bool>(CURRENT_QUERY)
            .bind(&self.mission)
            .bind(&self.conversation)
            .bind(&self.turn)
            .bind(&self.request)
            .bind(&self.original)
            .bind(selection)
            .bind(self.gate.revision)
            .fetch_one(&mut *db)
            .await
    }

    #[allow(dead_code, reason = "Retained for future callers")]
    pub(crate) async fn submit_sqlx(
        &self,
        tx: &mut SqliteConnection,
        args: &Value,
    ) -> sqlx::Result<Value> {
        if args.to_string().len() > 32 * 1024 {
            return Ok(error("invalid_adjustment"));
        }
        let Ok(proposal) = serde_json::from_value::<Proposal>(args.clone()) else {
            return Ok(error("invalid_adjustment"));
        };
        if serde_json::to_value(&proposal).map_err(|_| store::invalid_query())? != *args {
            return Ok(error("invalid_adjustment"));
        }
        let raw = serde_json::to_string(&proposal).map_err(|_| store::invalid_query())?;
        if let Some((old, receipt)) = receipt_sqlx(tx, &self.turn).await? {
            return Ok(if old == raw {
                receipt
            } else {
                error("idempotency_conflict")
            });
        }
        let Some(ids) = proposal_ids_valid(&proposal) else {
            return Ok(error("invalid_adjustment"));
        };
        let g = &self.gate;
        if gate_sqlx(tx, &self.turn, None).await?.as_ref() != Some(g)
            || pending_sqlx(tx, &g.build).await?
        {
            return Ok(error("stale_adjustment"));
        }
        let Lookup::Found(graph) = store::lookup_sqlx(tx, &self.mission).await? else {
            return Ok(error("stale_adjustment"));
        };
        if graph.build_id != g.build || graph.graph_state != "ready" {
            return Ok(error("stale_adjustment"));
        }
        let current = bounds_sqlx(tx, &graph).await?;
        let Some(affected) = affected_closure(&self.graph, &graph, &current, &proposal, ids) else {
            return Ok(error("stale_adjustment"));
        };
        match &proposal.outcome {
            Outcome::ApprovalRequired => {
                if g.phase == "in_review" {
                    return Ok(error("adjustment_requires_approval"));
                }
                journal_sqlx(tx, &self.turn, g, &raw, "{}", "approval_required").await?;
                if g.phase == "verify" {
                    interrupt_review_sqlx(tx, g).await?;
                }
                // Preserve the pinned Build and review history. Keeping the
                // Build version permits already-authorized Workers to settle.
                if sqlx::query(
                    "UPDATE lifecycle_state SET blocker='leader_approval_required'
                     WHERE build_id=? AND version=? AND blocker IS NULL",
                )
                .bind(&g.build)
                .bind(to_i64(g.version)?)
                .execute(&mut *tx)
                .await?
                .rows_affected()
                    != 1
                {
                    return Err(store::invalid_query());
                }
            }
            Outcome::Supplemental { slices } => {
                let chosen = current
                    .into_iter()
                    .filter(|(id, _)| affected.contains(id))
                    .collect::<BTreeMap<_, _>>();
                if !budget_sqlx(tx, g).await? {
                    return Ok(error("verify_budget"));
                }
                if !valid_graph_sqlx(tx, &graph, &chosen, slices).await? {
                    return Ok(error("invalid_adjustment_graph"));
                }
                // Validate every boundary before recording the hold. A live
                // integration (or completed but not integrated result) must
                // settle via the normal journal before a new request may target it.
                for s in graph
                    .slices
                    .iter()
                    .filter(|s| chosen.contains_key(&s.declaration.id))
                {
                    let o = toolkit::observe_sqlx(tx, &g.build, s).await?;
                    if unsafe_slice_boundary(g, s, &o) {
                        return Ok(error("unsafe_slice_boundary"));
                    }
                }
                journal_sqlx(
                    tx,
                    &self.turn,
                    g,
                    &raw,
                    &serde_json::to_string(&chosen).map_err(|_| store::invalid_query())?,
                    "holding",
                )
                .await?;
                for (id, binding) in &chosen {
                    sqlx::query("INSERT INTO leader_adjustment_fences VALUES(?,?)")
                        .bind(&self.turn)
                        .bind(id)
                        .execute(&mut *tx)
                        .await?;
                    if !binding.integrated
                        && let Some(attempt) = &binding.attempt
                    {
                        request_stop_sqlx(tx, attempt).await?;
                    }
                }
                if g.phase != "build" {
                    // Verify and unmerged In Review have no unsettled workers.
                    // Retire the review and publish corrections in one transaction.
                    if publish_sqlx(tx, &self.turn, &self.mission, g, &chosen, slices).await?
                        != Boundary::Safe
                    {
                        return Err(store::invalid_query());
                    }
                }
            }
        }
        Ok(receipt_sqlx(tx, &self.turn)
            .await?
            .ok_or_else(store::invalid_query)?
            .1)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    affected_slice_ids: Vec<String>,
    explanation: String,
    outcome: Outcome,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Outcome {
    Supplemental { slices: Vec<Declaration> },
    ApprovalRequired,
}

fn slice_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn proposal_ids_valid(proposal: &Proposal) -> Option<BTreeSet<&String>> {
    let ids = proposal.affected_slice_ids.iter().collect::<BTreeSet<_>>();
    if ids.len() != proposal.affected_slice_ids.len()
        || ids.len() > 64
        || ids.iter().any(|id| !slice_id(id))
        || proposal.explanation.trim().is_empty()
        || proposal.explanation.len() > 2048
    {
        return None;
    }
    Some(ids)
}

fn affected_closure(
    saved: &BTreeMap<String, Bound>,
    graph: &Snapshot,
    current: &BTreeMap<String, Bound>,
    proposal: &Proposal,
    ids: BTreeSet<&String>,
) -> Option<BTreeSet<String>> {
    if ids.iter().any(|id| !current.contains_key(*id)) {
        return None;
    }
    let mut affected = BTreeSet::new();
    for id in ids {
        if current.get(id) != saved.get(id) {
            return None;
        }
        affected.extend(toolkit::descendants(graph, id));
    }
    // Compare both sides of the closure: a new dependent or a changed
    // declaration may not inherit authority from an earlier graph.
    if affected != closure(saved, &proposal.affected_slice_ids)
        || affected.iter().any(|id| current.get(id) != saved.get(id))
    {
        return None;
    }
    Some(affected)
}

fn unsafe_slice_boundary(g: &Gate, s: &store::Published, o: &toolkit::Observed) -> bool {
    s.state == "preparing"
        || o.integration
        || o.uncertain
        || o.state.as_deref() == Some("needs_attention")
        || o.intent.is_some()
        || (o.unreaped && !o.live())
        || (s.attempt.is_some() && o.attempt.is_none() && s.state != "needs_attention")
        || (g.phase != "build" && (!o.integrated || o.unsettled()))
        || (o.integrated && o.state.as_deref() != Some("completed"))
}

fn closure(graph: &BTreeMap<String, Bound>, roots: &[String]) -> BTreeSet<String> {
    let mut ids = roots.iter().cloned().collect::<BTreeSet<_>>();
    loop {
        let count = ids.len();
        for (id, b) in graph {
            if b.declaration
                .depends_on
                .iter()
                .any(|parent| ids.contains(parent))
            {
                ids.insert(id.clone());
            }
        }
        if count == ids.len() {
            return ids;
        }
    }
}

fn error(code: &'static str) -> Value {
    json!({"error":code})
}

fn validate_extra_declarations<'a>(
    selected: &'a BTreeMap<String, Bound>,
    extra: &'a [Declaration],
) -> Option<BTreeSet<&'a str>> {
    let projects = selected
        .values()
        .map(|b| b.declaration.project_id.as_str())
        .collect::<BTreeSet<_>>();
    if !(1..=64).contains(&extra.len())
        || projects.is_empty()
        || extra
            .iter()
            .map(|s| s.project_id.as_str())
            .collect::<BTreeSet<_>>()
            != projects
        || extra.iter().any(|s| {
            !slice_id(&s.id)
                || s.title.trim().is_empty()
                || s.title.len() > 128
                || s.objective.trim().is_empty()
                || s.objective.len() > 2048
                || s.depends_on.len() > 32
                || s.worker
                    .as_ref()
                    .is_some_and(|w| !crate::lifecycle_contract::valid_worker(w))
        })
    {
        return None;
    }
    Some(projects)
}

fn validate_extra_graph(
    graph: &Snapshot,
    selected: &BTreeMap<String, Bound>,
    extra: &[Declaration],
) -> bool {
    let mut retired = graph
        .slices
        .iter()
        .filter(|s| s.retired)
        .map(|s| s.declaration.id.clone())
        .collect::<BTreeSet<_>>();
    retired.extend(
        selected
            .iter()
            .filter(|(_, s)| !s.integrated)
            .map(|(id, _)| id.clone()),
    );
    let mut all = graph.slices.iter().map(|s| s.slice()).collect::<Vec<_>>();
    all.extend_from_slice(extra);
    if !toolkit::valid_graph(&all, &retired) {
        return false;
    }
    // Never discard prerequisites at the cut. For each replaced Project,
    // inherit its external frontier (and already integrated affected slices).
    let declarations = all
        .iter()
        .map(|s| (s.id.as_str(), s))
        .collect::<BTreeMap<_, _>>();
    for s in extra {
        let mut ancestors = BTreeSet::new();
        let mut visit = s.depends_on.iter().map(String::as_str).collect::<Vec<_>>();
        while let Some(id) = visit.pop() {
            if ancestors.insert(id) {
                let Some(prior) = declarations.get(id) else {
                    return false;
                };
                visit.extend(prior.depends_on.iter().map(String::as_str));
            }
        }
        for old in selected
            .values()
            .filter(|b| b.declaration.project_id == s.project_id)
        {
            if (old.integrated && !ancestors.contains(old.declaration.id.as_str()))
                || old
                    .declaration
                    .depends_on
                    .iter()
                    .any(|id| !retired.contains(id) && !ancestors.contains(id.as_str()))
            {
                return false;
            }
        }
    }
    true
}

fn bound_matches(prior: &Bound, now: &Bound) -> bool {
    prior.declaration == now.declaration
        && prior.reservation == now.reservation
        && prior.attempt == now.attempt
        && prior.integrated == now.integrated
        && match (prior.version, now.version) {
            (Some(from), Some(to)) => {
                to >= from && to - from <= 1 && (!prior.integrated || to == from)
            }
            (None, None) => true,
            _ => false,
        }
}

async fn receipt_sqlx(
    db: &mut SqliteConnection,
    turn: &str,
) -> sqlx::Result<Option<(String, Value)>> {
    let row: Option<(String, String, Option<u32>)> = sqlx::query_as(RECEIPT_QUERY)
        .bind(turn)
        .fetch_optional(&mut *db)
        .await?;
    Ok(row.map(|(arguments, state, published_round)| {
        (
            arguments,
            json!({
                "operation_id": turn,
                "state": state,
                "published_round": published_round,
            }),
        )
    }))
}

async fn journal_sqlx(
    db: &mut SqliteConnection,
    turn: &str,
    g: &Gate,
    args: &str,
    bindings: &str,
    state: &str,
) -> sqlx::Result<()> {
    sqlx::query(JOURNAL_QUERY)
        .bind(turn)
        .bind(&g.build)
        .bind(args)
        .bind(bindings)
        .bind(to_i64(g.version)?)
        .bind(state)
        .execute(&mut *db)
        .await?;
    Ok(())
}

async fn budget_sqlx(db: &mut SqliteConnection, g: &Gate) -> sqlx::Result<bool> {
    if g.phase == "in_review" {
        // A new human request after a pass starts a new Verify window.
        return Ok(true);
    }
    let (start, allowance): (u32, u32) = sqlx::query_as(BUDGET_QUERY)
        .bind(&g.build)
        .fetch_optional(&mut *db)
        .await?
        .unwrap_or((1, 3));
    Ok(g.round
        .checked_sub(start)
        .is_some_and(|used| used < allowance))
}

async fn valid_graph_sqlx(
    db: &mut SqliteConnection,
    graph: &Snapshot,
    selected: &BTreeMap<String, Bound>,
    extra: &[Declaration],
) -> sqlx::Result<bool> {
    let Some(projects) = validate_extra_declarations(selected, extra) else {
        return Ok(false);
    };
    for project in projects {
        if !sqlx::query_scalar::<_, bool>(VALID_PROJECT_QUERY)
            .bind(&graph.build_id)
            .bind(project)
            .fetch_one(&mut *db)
            .await?
        {
            return Ok(false);
        }
    }
    Ok(validate_extra_graph(graph, selected, extra))
}

async fn request_stop_sqlx(db: &mut SqliteConnection, attempt: &str) -> sqlx::Result<()> {
    // Match the existing Worker cancel path. Live jobs retain ownership until
    // their supervisor records the stop and positive reap evidence.
    sqlx::query(REQUEST_STOP_CONTROL)
        .bind(attempt)
        .execute(&mut *db)
        .await?;
    sqlx::query(REQUEST_STOP_PAUSING)
        .bind(attempt)
        .execute(&mut *db)
        .await?;
    sqlx::query(REQUEST_STOP_CANCEL)
        .bind(attempt)
        .execute(&mut *db)
        .await?;
    Ok(())
}

async fn interrupt_review_sqlx(db: &mut SqliteConnection, g: &Gate) -> sqlx::Result<()> {
    let review = g.review.as_ref().ok_or_else(store::invalid_query)?;
    sqlx::query(INTERRUPT_REVIEW_QUERY)
        .bind(review)
        .execute(&mut *db)
        .await?;
    Ok(())
}

// Host work-slice scheduler calls this before proposing new reservations.
// A hold survives a process loss without re-dispatching a provider turn.
pub(super) async fn advance(tx: &mut SqliteConnection) -> sqlx::Result<()> {
    if !installed_sqlx(tx).await? {
        return Ok(());
    }
    let rows: Vec<(String, String, i64, String, String)> =
        sqlx::query_as(ADVANCE_QUERY).fetch_all(&mut *tx).await?;
    for (turn, mission, version, args, bindings) in rows {
        let version = to_u64(version)?;
        let proposal: Proposal = serde_json::from_str(&args).map_err(|_| store::invalid_query())?;
        let selected: BTreeMap<String, Bound> =
            serde_json::from_str(&bindings).map_err(|_| store::invalid_query())?;
        let Outcome::Supplemental { slices } = proposal.outcome else {
            return Err(store::invalid_query());
        };
        if let Some(g) = gate_sqlx(tx, &turn, Some(version)).await?
            && g.phase == "build"
            && publish_sqlx(tx, &turn, &mission, &g, &selected, &slices).await? != Boundary::Stale
        {
            // Either it published, or a scoped stop / unrelated lease is
            // still draining. No provider or filesystem work here.
            continue;
        }
        sqlx::query(
            "UPDATE leader_adjustments SET state='stale' WHERE turn_id=? AND state='holding'",
        )
        .bind(&turn)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
enum Boundary {
    Safe,
    Draining,
    Stale,
}

async fn binding_state_sqlx(
    db: &mut SqliteConnection,
    graph: &Snapshot,
    selected: &BTreeMap<String, Bound>,
) -> sqlx::Result<Boundary> {
    let current = bounds_sqlx(db, graph).await?;
    let mut draining = false;
    for (id, prior) in selected {
        let Some(now) = current.get(id) else {
            return Ok(Boundary::Stale);
        };
        if !bound_matches(prior, now) {
            return Ok(Boundary::Stale);
        }
        let s = graph
            .slices
            .iter()
            .find(|s| &s.declaration.id == id)
            .ok_or_else(store::invalid_query)?;
        let o = toolkit::observe_sqlx(db, &graph.build_id, s).await?;
        if o.uncertain
            || o.integration
            || o.intent.as_deref().is_some_and(|x| x != "cancel")
            || (o.state.as_deref() == Some("completed") && !prior.integrated)
            || (prior.integrated && o.state.as_deref() != Some("completed"))
        {
            return Ok(Boundary::Stale);
        }
        if o.unsettled() || o.intent.is_some() {
            draining = true;
        } else if !prior.integrated
            && !matches!(
                o.state.as_deref(),
                None | Some("cancelled" | "failed" | "needs_attention")
            )
        {
            return Ok(Boundary::Stale);
        }
    }
    Ok(if draining {
        Boundary::Draining
    } else {
        Boundary::Safe
    })
}

async fn publish_sqlx(
    tx: &mut SqliteConnection,
    turn: &str,
    mission: &str,
    g: &Gate,
    selected: &BTreeMap<String, Bound>,
    slices: &[Declaration],
) -> sqlx::Result<Boundary> {
    let Lookup::Found(graph) = store::lookup_sqlx(tx, mission).await? else {
        return Ok(Boundary::Stale);
    };
    if graph.build_id != g.build
        || graph.graph_state != "ready"
        || !valid_graph_sqlx(tx, &graph, selected, slices).await?
        || !budget_sqlx(tx, g).await?
    {
        return Ok(Boundary::Stale);
    }
    let boundary = binding_state_sqlx(tx, &graph, selected).await?;
    if boundary != Boundary::Safe {
        return Ok(boundary);
    }
    // Worker and integration leases also carry the lifecycle version. Let
    // unrelated live attempts finish normally; do not invalidate their leases
    // by advancing the round under them. Unrelated new work remains eligible.
    if sqlx::query_scalar::<_, bool>(UNSETTLED_LEASES_QUERY)
        .bind(&g.build)
        .fetch_one(&mut *tx)
        .await?
    {
        return Ok(Boundary::Draining);
    }
    let next = g.round.checked_add(1).ok_or_else(store::invalid_query)?;
    if g.phase != "build" {
        interrupt_review_sqlx(tx, g).await?;
    }
    if g.phase == "in_review" {
        let (request, direction): (String, String) =
            sqlx::query_as("SELECT request_id,prompt FROM specify_turns WHERE turn_id=?1")
                .bind(turn)
                .fetch_one(&mut *tx)
                .await?;
        sqlx::query(
            "INSERT INTO verify_windows(build_id,start_round,allowance,direction,request_id)
             VALUES(?1,?2,3,?3,?4) ON CONFLICT(build_id) DO UPDATE SET
             start_round=excluded.start_round,direction=excluded.direction,request_id=excluded.request_id",
        )
        .bind(&g.build)
        .bind(next)
        .bind(&direction)
        .bind(&request)
        .execute(&mut *tx)
        .await?;
    }
    for (id, b) in selected {
        if !b.integrated {
            sqlx::query(
                "INSERT INTO toolkit_slice_changes(build_id,slice_id,action,round)
                 VALUES(?,?,'cancel',?)",
            )
            .bind(&g.build)
            .bind(id)
            .bind(g.round)
            .execute(&mut *tx)
            .await?;
        }
    }
    sqlx::query("INSERT INTO lifecycle_rework(build_id,round,graph_json) VALUES(?,?,?)")
        .bind(&g.build)
        .bind(next)
        .bind(serde_json::to_string(slices).map_err(|_| store::invalid_query())?)
        .execute(&mut *tx)
        .await?;
    if sqlx::query(PUBLISH_LIFECYCLE_QUERY)
        .bind(next)
        .bind(&g.build)
        .bind(&g.phase)
        .bind(g.round)
        .bind(to_i64(g.version)?)
        .bind(&g.review)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        != 1
    {
        return Err(store::invalid_query());
    }
    if sqlx::query(PUBLISH_ADJUSTMENT_QUERY)
        .bind(next)
        .bind(turn)
        .bind(&g.build)
        .bind(to_i64(g.version)?)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        != 1
    {
        return Err(store::invalid_query());
    }
    // Exercise the normal persisted DAG decoder before committing any write.
    let Lookup::Found(after) = store::lookup_sqlx(tx, mission).await? else {
        return Err(store::invalid_query());
    };
    if after.build_id != g.build || after.graph_state != "ready" {
        return Err(store::invalid_query());
    }
    Ok(Boundary::Safe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reylo::sqlx::{Connection as _, sqlite::SqliteConnectOptions};
    use std::{fs, path::PathBuf};
    use uuid::Uuid;

    async fn fixture(c: &mut SqliteConnection, record_hold: bool) -> (String, String, String) {
        sqlx::raw_sql(concat!(
            "CREATE TABLE mission_approvals (
                 sequence INTEGER PRIMARY KEY, mission_id TEXT UNIQUE NOT NULL,
                 conversation_id TEXT UNIQUE NOT NULL
             );",
            include_str!("../../../tests/fixtures/schema/delivery-gate.sql"),
            include_str!("../../../tests/fixtures/schema/specify.sql"),
            include_str!("../../../tests/fixtures/schema/build.sql"),
            include_str!("../../../tests/fixtures/schema/work-slices.sql"),
            include_str!("../../../tests/fixtures/schema/lifecycle.sql"),
            include_str!("../../../tests/fixtures/schema/workers.sql"),
            include_str!("../../../tests/fixtures/schema/integration.sql"),
            include_str!("../../../tests/fixtures/schema/verify.sql"),
            include_str!("../../../tests/fixtures/schema/merge.sql"),
            include_str!("../../../tests/fixtures/schema/toolkit-lifecycle.sql"),
            include_str!("../../../tests/fixtures/schema/leader-adjustments.sql"),
        ))
        .execute(&mut *c)
        .await
        .unwrap();
        let mission = Uuid::new_v4().to_string();
        let build = Uuid::new_v4().to_string();
        let project = Uuid::new_v4().to_string();
        let turn = Uuid::new_v4().to_string();
        let conversation = Uuid::new_v4().to_string();
        let request = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO mission_approvals(mission_id,conversation_id) VALUES(?,?)")
            .bind(&mission)
            .bind(&conversation)
            .execute(&mut *c)
            .await
            .unwrap();
        sqlx::query("INSERT INTO mission_delivery_gate VALUES(?,1,1,?)")
            .bind(&mission)
            .bind(&build)
            .execute(&mut *c)
            .await
            .unwrap();
        sqlx::query("INSERT INTO build_authorizations(build_id,mission_id,revision,specification,state,error) VALUES(?,?,1,'{}','ready',NULL)")
            .bind(&build)
            .bind(&mission)
            .execute(&mut *c)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO build_members VALUES(?,?,'refs/heads/main',?,'m','{}',
             'directory','/unused','ready',NULL)",
        )
        .bind(&build)
        .bind(&project)
        .bind("a".repeat(40))
        .execute(&mut *c)
        .await
        .unwrap();
        let declaration = |id| {
            json!({
                "id":id,"project_id":project,"title":"Test","objective":"Test","depends_on":[]
            })
        };
        let original = json!({"slices":[declaration("a"),declaration("b")]});
        sqlx::query("INSERT INTO slice_generations VALUES(?,'generation','ready',NULL,?)")
            .bind(&build)
            .bind(original.to_string())
            .execute(&mut *c)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO lifecycle_state(build_id,phase,round,version) VALUES(?,'build',1,1)",
        )
        .bind(&build)
        .execute(&mut *c)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO specify_turns(turn_id,mission_id,request_id,prompt,selection,revision_at_submit,state)
             VALUES(?,?,?,'Fix A','{}',1,'running')",
        )
        .bind(&turn)
        .bind(&mission)
        .bind(&request)
        .execute(&mut *c)
        .await
        .unwrap();
        sqlx::query("INSERT INTO specify_operations VALUES(?,?,'turn','{}',?)")
            .bind(&request)
            .bind(&mission)
            .bind(&turn)
            .execute(&mut *c)
            .await
            .unwrap();
        sqlx::query("INSERT INTO leader_adjustment_messages VALUES(?,?,?,?,?,1,'build',1,1,NULL)")
            .bind(&turn)
            .bind(&mission)
            .bind(&conversation)
            .bind(&request)
            .bind(&build)
            .execute(&mut *c)
            .await
            .unwrap();
        if record_hold {
            let Lookup::Found(graph) = store::lookup_sqlx(c, &mission).await.unwrap() else {
                panic!()
            };
            let access = Access {
                mission: mission.clone(),
                conversation,
                turn: turn.clone(),
                request,
                original: "Fix A".into(),
                gate: gate_sqlx(c, &turn, None).await.unwrap().unwrap(),
                graph: bounds_sqlx(c, &graph).await.unwrap(),
            };
            let args = json!({"affected_slice_ids":["a"],"explanation":"Fix A",
            "outcome":{"kind":"supplemental","slices":[declaration("a2")]}});
            let mut tx = c.begin_with("BEGIN IMMEDIATE").await.unwrap();
            assert!(access.current_sqlx(&mut tx, "{}").await.unwrap());
            assert!(!access.current_sqlx(&mut tx, "other").await.unwrap());
            assert_eq!(
                access.submit_sqlx(&mut tx, &args).await.unwrap()["state"],
                "holding"
            );
            tx.commit().await.unwrap();
        }
        (mission, build, turn)
    }

    #[tokio::test]
    async fn review_feedback_keeps_integrated_work_and_requires_a_fresh_review() {
        let options = SqliteConnectOptions::new()
            .in_memory(true)
            .foreign_keys(true);
        let mut c = SqliteConnection::connect_with(&options).await.unwrap();
        let (mission, build, turn) = fixture(&mut c, false).await;
        let review = Uuid::new_v4().to_string();
        let attempt = Uuid::new_v4().to_string();
        let branch = format!("sakti/w/{mission}/{attempt}");
        let base = "a".repeat(40);
        let result = "b".repeat(40);
        let project: String =
            sqlx::query_scalar("SELECT project_id FROM build_members WHERE build_id=?")
                .bind(&build)
                .fetch_one(&mut c)
                .await
                .unwrap();
        sqlx::query(
            "INSERT INTO slice_attempts VALUES(?1,'a',?2,?3,?4,?5,'/worker','dir','prepared',NULL)",
        )
        .bind(&build)
        .bind(&project)
        .bind(&attempt)
        .bind(&base)
        .bind(&branch)
        .execute(&mut c)
        .await
        .unwrap();
        sqlx::raw_sql(
            "INSERT INTO lifecycle_worker_attempts
             SELECT attempt_id,build_id,slice_id,project_id,base_commit,branch,path,directory_id,
                    'completed',1,'full_access',NULL FROM slice_attempts;
             INSERT INTO lifecycle_current_workers
             SELECT build_id,slice_id,project_id,attempt_id FROM slice_attempts;
             INSERT INTO worker_control(attempt_id,selection_json) SELECT attempt_id,'{}' FROM slice_attempts;",
        )
        .execute(&mut c)
        .await
        .unwrap();
        sqlx::query("INSERT INTO lifecycle_completed_attempts VALUES(?,?)")
            .bind(&attempt)
            .bind(&result)
            .execute(&mut c)
            .await
            .unwrap();
        sqlx::query("INSERT INTO lifecycle_integrations VALUES(?1,'a',?2,?3,?4,?5)")
            .bind(&build)
            .bind(&project)
            .bind(&attempt)
            .bind(&base)
            .bind(&result)
            .execute(&mut c)
            .await
            .unwrap();
        let verdict = json!({"verdict":"passed","summary":"accepted"}).to_string();
        sqlx::query("INSERT INTO lifecycle_reviews VALUES(?,?,1,'{}',?)")
            .bind(&review)
            .bind(&build)
            .bind(&verdict)
            .execute(&mut c)
            .await
            .unwrap();
        sqlx::query("UPDATE lifecycle_state SET phase='in_review',review_id=?1")
            .bind(&review)
            .execute(&mut c)
            .await
            .unwrap();
        sqlx::query("UPDATE leader_adjustment_messages SET phase='in_review',review_id=?1")
            .bind(&review)
            .execute(&mut c)
            .await
            .unwrap();
        let (conversation, request): (String, String) =
            sqlx::query_as("SELECT conversation_id,request_id FROM leader_adjustment_messages")
                .fetch_one(&mut c)
                .await
                .unwrap();
        let Lookup::Found(graph) = store::lookup_sqlx(&mut c, &mission).await.unwrap() else {
            panic!()
        };
        let access = Access {
            mission: mission.clone(),
            conversation,
            turn: turn.clone(),
            request: request.clone(),
            original: "Fix A".into(),
            gate: gate_sqlx(&mut c, &turn, None).await.unwrap().unwrap(),
            graph: bounds_sqlx(&mut c, &graph).await.unwrap(),
        };
        let args = json!({"affected_slice_ids":["a"],"explanation":"Fix A",
        "outcome":{"kind":"supplemental","slices":[{
            "id":"a2","project_id":project,"title":"Correction","objective":"Fix A","depends_on":["a"]
        }]}});
        let mut tx = c.begin_with("BEGIN IMMEDIATE").await.unwrap();
        sqlx::query(
            "INSERT INTO mission_merge_operations
             (operation_id,mission_id,request_id,build_id,review_id,authority,claimed_version,state)
             VALUES('merge',?1,'merge-request',?2,?3,'{}',1,'queued')",
        )
        .bind(&mission)
        .bind(&build)
        .bind(&review)
        .execute(&mut *tx)
        .await
        .unwrap();
        assert_eq!(
            access.submit_sqlx(&mut tx, &args).await.unwrap()["error"],
            "stale_adjustment"
        );
        tx.rollback().await.unwrap();

        let mut tx = c.begin_with("BEGIN IMMEDIATE").await.unwrap();
        assert!(access.current_sqlx(&mut tx, "{}").await.unwrap());
        assert_eq!(
            access.submit_sqlx(&mut tx, &args).await.unwrap()["published_round"],
            2
        );
        tx.commit().await.unwrap();

        let state: (String, u32, i64, Option<String>) =
            sqlx::query_as("SELECT phase,round,version,review_id FROM lifecycle_state")
                .fetch_one(&mut c)
                .await
                .unwrap();
        assert_eq!(state, ("build".into(), 2, 2, None));
        let window: (u32, String, String) =
            sqlx::query_as("SELECT start_round,direction,request_id FROM verify_windows")
                .fetch_one(&mut c)
                .await
                .unwrap();
        assert_eq!(window, (2, "Fix A".into(), request));
        let saved_verdict: String =
            sqlx::query_scalar("SELECT verdict_json FROM lifecycle_reviews WHERE review_id=?")
                .bind(&review)
                .fetch_one(&mut c)
                .await
                .unwrap();
        assert_eq!(saved_verdict, verdict);
        let Lookup::Found(after) = store::lookup_sqlx(&mut c, &mission).await.unwrap() else {
            panic!()
        };
        assert!(!after.slices[0].retired);
        assert_eq!(after.slices[2].declaration.depends_on, ["a"]);
        assert!(
            toolkit::observe_sqlx(&mut c, &build, &after.slices[0])
                .await
                .unwrap()
                .integrated
        );
    }

    async fn pump(c: &mut SqliteConnection) {
        let mut tx = c.begin_with("BEGIN IMMEDIATE").await.unwrap();
        advance(&mut tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn hold_reopens_parked_and_only_exact_resume_all_rebinds() {
        let temp =
            Scratch(std::env::temp_dir().join(format!("sakti-adjustment-{}", Uuid::new_v4())));
        fs::create_dir(&temp.0).unwrap();
        let path = temp.0.join("hold.sqlite3");
        let options = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true)
            .foreign_keys(true);
        let mut c = SqliteConnection::connect_with(&options).await.unwrap();
        let (mission, build, turn) = fixture(&mut c, true).await;
        sqlx::query("UPDATE lifecycle_state SET resume_required=1,version=2")
            .execute(&mut c)
            .await
            .unwrap();
        sqlx::query("UPDATE specify_turns SET state='interrupted',error='host_interrupted'")
            .execute(&mut c)
            .await
            .unwrap();
        drop(c);
        let mut c = SqliteConnection::connect_with(&options).await.unwrap();
        pump(&mut c).await;
        assert_eq!(
            receipt_sqlx(&mut c, &turn).await.unwrap().unwrap().1["state"],
            "holding"
        );
        assert_eq!(
            held_sqlx(&mut c, &build).await.unwrap(),
            BTreeSet::from(["a".to_owned()])
        );
        let mut tx = c.begin_with("BEGIN IMMEDIATE").await.unwrap();
        sqlx::query("UPDATE lifecycle_state SET resume_required=0,version=3")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE leader_adjustments AS j SET expected_version = ?1
             WHERE j.build_id = ?2 AND j.state = 'holding' AND j.expected_version = ?3
               AND EXISTS(
                   SELECT 1 FROM leader_adjustment_messages h
                   JOIN lifecycle_state s USING(build_id)
                   JOIN build_authorizations b USING(build_id, mission_id)
                   JOIN mission_delivery_gate g USING(build_id, mission_id)
                   WHERE h.turn_id = j.turn_id AND h.build_id = j.build_id
                     AND s.version = ?1 AND s.resume_required = 0 AND s.blocker IS NULL
                     AND s.phase = h.phase AND s.round = h.round AND s.review_id IS h.review_id
                     AND b.state = 'ready' AND b.revision = h.revision
                     AND g.spec_revision = h.revision AND g.approved_revision = h.revision
               )",
        )
        .bind(3i64)
        .bind(&build)
        .bind(1i64)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        pump(&mut c).await;
        let applied = receipt_sqlx(&mut c, &turn).await.unwrap().unwrap().1;
        assert_eq!(applied["state"], "applied");
        assert_eq!(applied["published_round"], 2);
        let Lookup::Found(graph) = store::lookup_sqlx(&mut c, &mission).await.unwrap() else {
            panic!()
        };
        assert_eq!(graph.slices.len(), 3);
        assert!(graph.slices[0].retired);
        assert!(!graph.slices[1].retired);
        assert_eq!(graph.slices[2].declaration.id, "a2");
        pump(&mut c).await;
        assert_eq!(
            receipt_sqlx(&mut c, &turn).await.unwrap().unwrap().1,
            applied
        );
    }

    #[tokio::test]
    async fn changed_reservation_keeps_fence_instead_of_retargeting() {
        let options = SqliteConnectOptions::new()
            .in_memory(true)
            .foreign_keys(true);
        let mut c = SqliteConnection::connect_with(&options).await.unwrap();
        let (mission, build, turn) = fixture(&mut c, true).await;
        let attempt = Uuid::new_v4().to_string();
        let replacement = format!("sakti/w/{mission}/{attempt}");
        sqlx::query(
            "INSERT INTO slice_attempts
             SELECT build_id,'a',project_id,?1,?2,?3,'/unclaimed',NULL,'preparing',NULL
             FROM build_members WHERE build_id=?4",
        )
        .bind(&attempt)
        .bind("a".repeat(40))
        .bind(&replacement)
        .bind(&build)
        .execute(&mut c)
        .await
        .unwrap();
        pump(&mut c).await;
        assert_eq!(
            receipt_sqlx(&mut c, &turn).await.unwrap().unwrap().1["state"],
            "stale"
        );
        assert_eq!(
            held_sqlx(&mut c, &build).await.unwrap(),
            BTreeSet::from(["a".to_owned()])
        );
        assert!(
            sqlx::query_scalar::<_, bool>("SELECT NOT EXISTS(SELECT 1 FROM lifecycle_rework)")
                .fetch_one(&mut c)
                .await
                .unwrap()
        );
    }
}
