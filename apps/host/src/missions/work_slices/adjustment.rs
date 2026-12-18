//! Human-turn-scoped Build intervention. All journal/graph changes use the same
//! immediate writer as reservations, Worker completion, integration and Verify.
use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, Error, OptionalExtension, Result, Transaction, params};
use sakti_protocol::{Mission, MissionTurn};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    graph::Declaration,
    store::{self, Lookup, Snapshot},
    toolkit,
};

const BAD: Error = Error::InvalidQuery;

pub(crate) fn installed(c: &Connection) -> Result<bool> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema
         WHERE type='table' AND name='leader_adjustments')",
        [],
        |r| r.get(0),
    )
}

pub(crate) fn pending(c: &Connection, build: &str) -> Result<bool> {
    Ok(installed(c)?
        && c.query_row(
            "SELECT EXISTS(SELECT 1 FROM leader_adjustments WHERE build_id=? AND state!='applied')",
            [build],
            |r| r.get(0),
        )?)
}

pub(crate) fn held(c: &Connection, build: &str) -> Result<BTreeSet<String>> {
    if !installed(c)? {
        return Ok(BTreeSet::new());
    }
    c.prepare(
        "SELECT f.slice_id FROM leader_adjustment_fences f
         JOIN leader_adjustments j USING(turn_id)
         WHERE j.build_id=? AND j.state IN ('holding','stale')",
    )?
    .query_map([build], |r| r.get(0))?
    .collect()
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

fn gate(c: &Connection, turn: &str, version: Option<u64>) -> Result<Option<Gate>> {
    let gate = c
        .query_row(
            "SELECT h.build_id,h.revision,h.phase,h.round,s.version,h.review_id
         FROM leader_adjustment_messages h
         JOIN mission_delivery_gate g USING(build_id,mission_id)
         JOIN build_authorizations b USING(build_id,mission_id)
         JOIN lifecycle_state s USING(build_id)
         WHERE h.turn_id=?1 AND b.state='ready' AND b.revision=h.revision
           AND g.spec_revision=h.revision AND g.approved_revision=h.revision
           AND s.phase=h.phase AND s.round=h.round AND s.review_id IS h.review_id
           AND s.version=coalesce(?2,h.version) AND s.resume_required=0 AND s.blocker IS NULL",
            params![turn, version],
            |r| {
                Ok(Gate {
                    build: r.get(0)?,
                    revision: r.get(1)?,
                    phase: r.get(2)?,
                    round: r.get(3)?,
                    version: r.get(4)?,
                    review: r.get(5)?,
                })
            },
        )
        .optional()?;
    if let Some(gate) = &gate
        && gate.phase == "in_review"
        && c.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM lifecycle_reviews
                               WHERE build_id=?1 AND review_id=?2 AND round=?3
                                 AND json_extract(verdict_json,'$.verdict')='passed')
                 OR EXISTS(SELECT 1 FROM lifecycle_merged_projects WHERE build_id=?1)
                 OR EXISTS(SELECT 1 FROM mission_merge_operations WHERE build_id=?1
                           AND state IN ('queued','running','recovering'))
                 OR EXISTS(SELECT 1 FROM mission_merge_steps JOIN mission_merge_operations USING(operation_id)
                           WHERE build_id=?1 AND mission_merge_steps.state IN ('merging','repairing','uncertain'))",
            params![gate.build, gate.review, gate.round],
            |row| row.get::<_, bool>(0),
        )?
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

fn bounds(c: &Connection, graph: &Snapshot) -> Result<BTreeMap<String, Bound>> {
    graph
        .slices
        .iter()
        .filter(|s| !s.retired)
        .map(|s| {
            let o = toolkit::observe(c, &graph.build_id, s)?;
            Ok((
                s.declaration.id.clone(),
                Bound {
                    declaration: s.slice(),
                    reservation: s.attempt.as_ref().map(|a| a.attempt_id.clone()),
                    attempt: o.attempt,
                    version: o.version,
                    integrated: o.integrated,
                },
            ))
        })
        .collect()
}

pub(crate) fn capture(
    c: &Connection,
    mission: &Mission,
    turn: &MissionTurn,
) -> Result<Option<Access>> {
    let Some(request) = &turn.request_id else {
        return Ok(None);
    };
    let Some(gate) = gate(c, &turn.turn_id, None)? else {
        return Ok(None);
    };
    let Lookup::Found(graph) = store::lookup(c, &mission.mission_id)? else {
        return Ok(None);
    };
    if graph.build_id != gate.build || graph.graph_state != "ready" || pending(c, &gate.build)? {
        return Ok(None);
    }
    Ok(Some(Access {
        mission: mission.mission_id.clone(),
        conversation: mission.conversation_id.clone(),
        turn: turn.turn_id.clone(),
        request: request.clone(),
        original: turn.user_text.clone(),
        gate,
        graph: bounds(c, &graph)?,
    }))
}

impl Access {
    // After application even an exact retry must still be inside this live
    // authorizing turn. Do not re-evaluate the old gate before reading a receipt.
    pub(crate) fn current(&self, c: &Connection, selection: &str) -> Result<bool> {
        c.query_row(
            "SELECT EXISTS(SELECT 1 FROM leader_adjustment_messages h
             JOIN mission_approvals a USING(mission_id,conversation_id)
             JOIN specify_turns t USING(turn_id,mission_id,request_id)
             JOIN specify_operations o USING(mission_id,request_id)
             WHERE h.mission_id=?1 AND h.conversation_id=?2 AND h.turn_id=?3 AND h.request_id=?4
               AND t.prompt=?5 AND t.selection=?6
               AND t.revision_at_submit=h.revision AND h.revision=?7
               AND o.kind='turn' AND o.result_key=t.turn_id
               AND t.state='running' AND t.cancel_requested=0)",
            params![
                self.mission,
                self.conversation,
                self.turn,
                self.request,
                self.original,
                selection,
                self.gate.revision
            ],
            |r| r.get(0),
        )
    }

    pub(crate) fn submit(&self, tx: &Transaction<'_>, args: &Value) -> Result<Value> {
        if args.to_string().len() > 32 * 1024 {
            return Ok(error("invalid_adjustment"));
        }
        let Ok(proposal) = serde_json::from_value::<Proposal>(args.clone()) else {
            return Ok(error("invalid_adjustment"));
        };
        if serde_json::to_value(&proposal).map_err(|_| BAD)? != *args {
            return Ok(error("invalid_adjustment"));
        }
        let raw = serde_json::to_string(&proposal).map_err(|_| BAD)?;
        if let Some((old, receipt)) = receipt(tx, &self.turn)? {
            return Ok(if old == raw {
                receipt
            } else {
                error("idempotency_conflict")
            });
        }
        let ids = proposal.affected_slice_ids.iter().collect::<BTreeSet<_>>();
        if ids.len() != proposal.affected_slice_ids.len()
            || ids.len() > 64
            || ids.iter().any(|id| !slice_id(id))
            || proposal.explanation.trim().is_empty()
            || proposal.explanation.len() > 2048
        {
            return Ok(error("invalid_adjustment"));
        }
        let g = &self.gate;
        if gate(tx, &self.turn, None)?.as_ref() != Some(g) || pending(tx, &g.build)? {
            return Ok(error("stale_adjustment"));
        }
        let Lookup::Found(graph) = store::lookup(tx, &self.mission)? else {
            return Ok(error("stale_adjustment"));
        };
        if graph.build_id != g.build || graph.graph_state != "ready" {
            return Ok(error("stale_adjustment"));
        }
        let current = bounds(tx, &graph)?;
        if ids.iter().any(|id| !current.contains_key(*id)) {
            return Ok(error("stale_adjustment"));
        }
        let mut affected = BTreeSet::new();
        for id in ids {
            if current.get(id) != self.graph.get(id) {
                return Ok(error("stale_adjustment"));
            }
            affected.extend(toolkit::descendants(&graph, id));
        }
        // Compare both sides of the closure: a new dependent or a changed
        // declaration may not inherit authority from an earlier graph.
        if affected != closure(&self.graph, &proposal.affected_slice_ids)
            || affected
                .iter()
                .any(|id| current.get(id) != self.graph.get(id))
        {
            return Ok(error("stale_adjustment"));
        }
        match &proposal.outcome {
            Outcome::ApprovalRequired => {
                if g.phase == "in_review" {
                    return Ok(error("adjustment_requires_approval"));
                }
                journal(tx, &self.turn, g, &raw, "{}", "approval_required")?;
                if g.phase == "verify" {
                    interrupt_review(tx, g)?;
                }
                // Preserve the pinned Build and review history. Keeping the
                // Build version permits already-authorized Workers to settle.
                if tx.execute(
                    "UPDATE lifecycle_state SET blocker='leader_approval_required'
                     WHERE build_id=? AND version=? AND blocker IS NULL",
                    params![g.build, g.version],
                )? != 1
                {
                    return Err(BAD);
                }
            }
            Outcome::Supplemental { slices } => {
                let chosen = current
                    .into_iter()
                    .filter(|(id, _)| affected.contains(id))
                    .collect::<BTreeMap<_, _>>();
                if !budget(tx, g)? {
                    return Ok(error("verify_budget"));
                }
                if !valid_graph(tx, &graph, &chosen, slices)? {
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
                    let o = toolkit::observe(tx, &g.build, s)?;
                    if s.state == "preparing"
                        || o.integration
                        || o.uncertain
                        || o.state.as_deref() == Some("needs_attention")
                        || o.intent.is_some()
                        || (o.unreaped && !o.live())
                        || (s.attempt.is_some()
                            && o.attempt.is_none()
                            && s.state != "needs_attention")
                        || (g.phase != "build" && (!o.integrated || o.unsettled()))
                        || (o.integrated && o.state.as_deref() != Some("completed"))
                    {
                        return Ok(error("unsafe_slice_boundary"));
                    }
                }
                journal(
                    tx,
                    &self.turn,
                    g,
                    &raw,
                    &serde_json::to_string(&chosen).map_err(|_| BAD)?,
                    "holding",
                )?;
                for (id, binding) in &chosen {
                    tx.execute(
                        "INSERT INTO leader_adjustment_fences VALUES(?,?)",
                        params![self.turn, id],
                    )?;
                    if !binding.integrated
                        && let Some(attempt) = &binding.attempt
                    {
                        request_stop(tx, attempt)?;
                    }
                }
                if g.phase != "build" {
                    // Verify and unmerged In Review have no unsettled workers.
                    // Retire the review and publish corrections in one transaction.
                    if publish(tx, &self.turn, &self.mission, g, &chosen, slices)? != Boundary::Safe
                    {
                        return Err(BAD);
                    }
                }
            }
        }
        Ok(receipt(tx, &self.turn)?.ok_or(BAD)?.1)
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

fn receipt(c: &Connection, turn: &str) -> Result<Option<(String, Value)>> {
    c.query_row(
        "SELECT arguments,state,published_round FROM leader_adjustments WHERE turn_id=?",
        [turn],
        |r| {
            Ok((
                r.get(0)?,
                json!({
                    "operation_id":turn,"state":r.get::<_, String>(1)?,
                    "published_round":r.get::<_, Option<u32>>(2)?
                }),
            ))
        },
    )
    .optional()
}

fn journal(
    c: &Connection,
    turn: &str,
    g: &Gate,
    args: &str,
    bindings: &str,
    state: &str,
) -> Result<()> {
    c.execute(
        "INSERT INTO leader_adjustments(turn_id,build_id,arguments,bindings,expected_version,state)
         VALUES(?,?,?,?,?,?)",
        params![turn, g.build, args, bindings, g.version, state],
    )?;
    Ok(())
}

fn budget(c: &Connection, g: &Gate) -> Result<bool> {
    if g.phase == "in_review" {
        // A new human request after a pass starts a new Verify window.
        return Ok(true);
    }
    let (start, allowance): (u32, u32) = c
        .query_row(
            "SELECT start_round,allowance FROM verify_windows WHERE build_id=?",
            [&g.build],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or((1, 3));
    Ok(g.round
        .checked_sub(start)
        .is_some_and(|used| used < allowance))
}

fn valid_graph(
    c: &Connection,
    graph: &Snapshot,
    selected: &BTreeMap<String, Bound>,
    extra: &[Declaration],
) -> Result<bool> {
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
        return Ok(false);
    }
    for project in projects {
        if !c.query_row(
            "SELECT EXISTS(SELECT 1 FROM build_members WHERE build_id=?1 AND project_id=?2 AND state='ready')
               AND NOT EXISTS(SELECT 1 FROM lifecycle_merged_projects WHERE build_id=?1 AND project_id=?2)",
            params![graph.build_id, project], |r| r.get::<_, bool>(0),
        )? {
            return Ok(false);
        }
    }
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
        return Ok(false);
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
                    return Ok(false);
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
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn request_stop(c: &Connection, attempt: &str) -> Result<()> {
    // Match the existing Worker cancel path. Live jobs retain ownership until
    // their supervisor records the stop and positive reap evidence.
    c.execute(
        "UPDATE worker_control SET intent='cancel' WHERE attempt_id=?1
           AND EXISTS(SELECT 1 FROM lifecycle_worker_attempts WHERE attempt_id=?1
                      AND state IN ('starting','running','pausing'))",
        [attempt],
    )?;
    c.execute(
        "UPDATE lifecycle_worker_attempts SET state='pausing' WHERE attempt_id=?
           AND state IN ('starting','running','pausing')",
        [attempt],
    )?;
    c.execute(
        "UPDATE lifecycle_worker_attempts SET state='cancelled',version=version+1,error_code='user_cancelled'
         WHERE attempt_id=? AND state IN ('prepared','paused','interrupted','waiting_permission')",
        [attempt],
    )?;
    Ok(())
}

fn interrupt_review(c: &Connection, g: &Gate) -> Result<()> {
    let review = g.review.as_ref().ok_or(BAD)?;
    c.execute(
        "UPDATE verify_runs SET state='interrupted',error_code='stale_state',
           dispatch=CASE state WHEN 'running' THEN 'dispatched' ELSE 'not_dispatched' END
         WHERE review_id=? AND state IN ('queued','running')",
        [review],
    )?;
    Ok(())
}

// Host work-slice scheduler calls this before proposing new reservations.
// A hold survives a process loss without re-dispatching a provider turn.
pub(super) fn advance(tx: &Transaction<'_>) -> Result<()> {
    if !installed(tx)? {
        return Ok(());
    }
    let rows = tx
        .prepare(
            "SELECT j.turn_id,h.mission_id,j.expected_version,j.arguments,j.bindings
           FROM leader_adjustments j JOIN leader_adjustment_messages h USING(turn_id,build_id)
           JOIN lifecycle_state s USING(build_id)
          WHERE j.state='holding' AND s.resume_required=0 ORDER BY j.rowid",
        )?
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, u64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>>>()?;
    for (turn, mission, version, args, bindings) in rows {
        let proposal: Proposal = serde_json::from_str(&args).map_err(|_| BAD)?;
        let selected: BTreeMap<String, Bound> = serde_json::from_str(&bindings).map_err(|_| BAD)?;
        let Outcome::Supplemental { slices } = proposal.outcome else {
            return Err(BAD);
        };
        if let Some(g) = gate(tx, &turn, Some(version))?
            && g.phase == "build"
            && publish(tx, &turn, &mission, &g, &selected, &slices)? != Boundary::Stale
        {
            // Either it published, or a scoped stop / unrelated lease is
            // still draining. No provider or filesystem work here.
            continue;
        }
        tx.execute(
            "UPDATE leader_adjustments SET state='stale' WHERE turn_id=? AND state='holding'",
            [&turn],
        )?;
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
enum Boundary {
    Safe,
    Draining,
    Stale,
}

fn binding_state(
    c: &Connection,
    graph: &Snapshot,
    selected: &BTreeMap<String, Bound>,
) -> Result<Boundary> {
    let current = bounds(c, graph)?;
    let mut draining = false;
    for (id, prior) in selected {
        let Some(now) = current.get(id) else {
            return Ok(Boundary::Stale);
        };
        if prior.declaration != now.declaration
            || prior.reservation != now.reservation
            || prior.attempt != now.attempt
            || prior.integrated != now.integrated
            || match (prior.version, now.version) {
                (Some(from), Some(to)) => {
                    to < from || to - from > 1 || (prior.integrated && to != from)
                }
                (None, None) => false,
                _ => true,
            }
        {
            return Ok(Boundary::Stale);
        }
        let s = graph
            .slices
            .iter()
            .find(|s| &s.declaration.id == id)
            .ok_or(BAD)?;
        let o = toolkit::observe(c, &graph.build_id, s)?;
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

fn publish(
    tx: &Transaction<'_>,
    turn: &str,
    mission: &str,
    g: &Gate,
    selected: &BTreeMap<String, Bound>,
    slices: &[Declaration],
) -> Result<Boundary> {
    let Lookup::Found(graph) = store::lookup(tx, mission)? else {
        return Ok(Boundary::Stale);
    };
    if graph.build_id != g.build
        || graph.graph_state != "ready"
        || !valid_graph(tx, &graph, selected, slices)?
        || !budget(tx, g)?
    {
        return Ok(Boundary::Stale);
    }
    let boundary = binding_state(tx, &graph, selected)?;
    if boundary != Boundary::Safe {
        return Ok(boundary);
    }
    // Worker and integration leases also carry the lifecycle version. Let
    // unrelated live attempts finish normally; do not invalidate their leases
    // by advancing the round under them. Unrelated new work remains eligible.
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts WHERE build_id=?1
                         AND state IN ('starting','running','pausing'))
             OR EXISTS(SELECT 1 FROM worker_runs r JOIN lifecycle_worker_attempts w USING(attempt_id)
                         WHERE w.build_id=?1 AND r.reaped=0)
             OR EXISTS(SELECT 1 FROM wi_operations WHERE build_id=?1
                         AND state IN ('checking','applying','recovering'))
             OR EXISTS(SELECT 1 FROM slice_attempts WHERE build_id=?1 AND state='preparing')",
        [&g.build], |r| r.get::<_, bool>(0),
    )? {
        return Ok(Boundary::Draining);
    }
    let next = g.round.checked_add(1).ok_or(BAD)?;
    if g.phase != "build" {
        interrupt_review(tx, g)?;
    }
    if g.phase == "in_review" {
        let (request, direction): (String, String) = tx.query_row(
            "SELECT request_id,prompt FROM specify_turns WHERE turn_id=?1",
            [turn],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        tx.execute(
            "INSERT INTO verify_windows(build_id,start_round,allowance,direction,request_id)
             VALUES(?1,?2,3,?3,?4) ON CONFLICT(build_id) DO UPDATE SET
             start_round=excluded.start_round,direction=excluded.direction,request_id=excluded.request_id",
            params![g.build, next, direction, request],
        )?;
    }
    for (id, b) in selected {
        if !b.integrated {
            tx.execute(
                "INSERT INTO toolkit_slice_changes(build_id,slice_id,action,round)
                 VALUES(?,?,'cancel',?)",
                params![g.build, id, g.round],
            )?;
        }
    }
    tx.execute(
        "INSERT INTO lifecycle_rework(build_id,round,graph_json) VALUES(?,?,?)",
        params![
            g.build,
            next,
            serde_json::to_string(slices).map_err(|_| BAD)?
        ],
    )?;
    if tx.execute(
        "UPDATE lifecycle_state SET phase='build',round=?,version=version+1,review_id=NULL
          WHERE build_id=? AND phase=? AND round=? AND version=? AND review_id IS ?
            AND resume_required=0 AND blocker IS NULL AND version<9223372036854775807",
        params![next, g.build, g.phase, g.round, g.version, g.review],
    )? != 1
    {
        return Err(BAD);
    }
    if tx.execute(
        "UPDATE leader_adjustments SET state='applied',published_round=?
         WHERE turn_id=? AND build_id=? AND state='holding' AND expected_version=?",
        params![next, turn, g.build, g.version],
    )? != 1
    {
        return Err(BAD);
    }
    // Exercise the normal persisted DAG decoder before committing any write.
    let Lookup::Found(after) = store::lookup(tx, mission)? else {
        return Err(BAD);
    };
    if after.build_id != g.build || after.graph_state != "ready" {
        return Err(BAD);
    }
    Ok(Boundary::Safe)
}

// Called only after the existing Resume All clears its own boot barrier, in
// the same transaction. Only the exact park/resume increments may rebind.
pub(crate) fn resumed(c: &Connection, build: &str, parked_version: u64) -> Result<()> {
    if !installed(c)? {
        return Ok(());
    }
    let Some(before) = parked_version.checked_sub(1) else {
        return Ok(());
    };
    let after = parked_version.checked_add(1).ok_or(BAD)?;
    c.execute(
        "UPDATE leader_adjustments AS j SET expected_version=?1
          WHERE j.build_id=?2 AND j.state='holding' AND j.expected_version=?3
            AND EXISTS(SELECT 1 FROM leader_adjustment_messages h
                       JOIN lifecycle_state s USING(build_id)
                       JOIN build_authorizations b USING(build_id,mission_id)
                       JOIN mission_delivery_gate g USING(build_id,mission_id)
                       WHERE h.turn_id=j.turn_id AND h.build_id=j.build_id
                         AND s.version=?1 AND s.resume_required=0 AND s.blocker IS NULL
                         AND s.phase=h.phase AND s.round=h.round AND s.review_id IS h.review_id
                         AND b.state='ready' AND b.revision=h.revision
                         AND g.spec_revision=h.revision AND g.approved_revision=h.revision)",
        params![after, build, before],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::TransactionBehavior;
    use std::{fs, path::PathBuf};
    use uuid::Uuid;

    fn fixture(c: &mut Connection, record_hold: bool) -> (String, String, String) {
        c.execute_batch(concat!(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE mission_approvals (
                 sequence INTEGER PRIMARY KEY, mission_id TEXT UNIQUE NOT NULL,
                 conversation_id TEXT UNIQUE NOT NULL
             );",
            include_str!("../../../sql/migrations/005-delivery-gate.sql"),
            include_str!("../../../sql/migrations/006-specify.sql"),
            include_str!("../../../sql/migrations/007-build.sql"),
            include_str!("../../../sql/migrations/008-work-slices.sql"),
            include_str!("../../../sql/migrations/010a-lifecycle.sql"),
            include_str!("../../../sql/migrations/010b-workers.sql"),
            include_str!("../../../sql/migrations/010c-integration.sql"),
            include_str!("../../../sql/migrations/010d-verify.sql"),
            include_str!("../../../sql/migrations/010e-merge.sql"),
            include_str!("../../../sql/migrations/startup-toolkit-lifecycle.sql"),
            include_str!("../../../sql/migrations/startup-leader-adjustments.sql"),
        ))
        .unwrap();
        let mission = Uuid::new_v4().to_string();
        let build = Uuid::new_v4().to_string();
        let project = Uuid::new_v4().to_string();
        let turn = Uuid::new_v4().to_string();
        let conversation = Uuid::new_v4().to_string();
        let request = Uuid::new_v4().to_string();
        c.execute(
            "INSERT INTO mission_approvals(mission_id,conversation_id) VALUES(?,?)",
            params![mission, conversation],
        )
        .unwrap();
        c.execute(
            "INSERT INTO mission_delivery_gate VALUES(?,1,1,?)",
            params![mission, build],
        )
        .unwrap();
        c.execute(
            "INSERT INTO build_authorizations VALUES(?,?,1,'{}','ready',NULL)",
            params![build, mission],
        )
        .unwrap();
        c.execute(
            "INSERT INTO build_members VALUES(?,?,'refs/heads/main',?,'m','{}',
             'directory','/unused','ready',NULL)",
            params![build, project, "a".repeat(40)],
        )
        .unwrap();
        let declaration = |id| {
            json!({
                "id":id,"project_id":project,"title":"Test","objective":"Test","depends_on":[]
            })
        };
        let original = json!({"slices":[declaration("a"),declaration("b")]});
        c.execute(
            "INSERT INTO slice_generations VALUES(?,'generation','ready',NULL,?)",
            params![build, original.to_string()],
        )
        .unwrap();
        c.execute(
            "INSERT INTO lifecycle_state(build_id,phase,round,version) VALUES(?,'build',1,1)",
            [&build],
        )
        .unwrap();
        c.execute(
            "INSERT INTO specify_turns(turn_id,mission_id,request_id,prompt,selection,revision_at_submit,state)
             VALUES(?,?,?,'Fix A','{}',1,'running')",
            params![turn,mission,request],
        ).unwrap();
        c.execute(
            "INSERT INTO specify_operations VALUES(?,?,'turn','{}',?)",
            params![request, mission, turn],
        )
        .unwrap();
        c.execute(
            "INSERT INTO leader_adjustment_messages VALUES(?,?,?,?,?,1,'build',1,1,NULL)",
            params![turn, mission, conversation, request, build],
        )
        .unwrap();
        if record_hold {
            let Lookup::Found(graph) = store::lookup(c, &mission).unwrap() else {
                panic!()
            };
            let access = Access {
                mission: mission.clone(),
                conversation,
                turn: turn.clone(),
                request,
                original: "Fix A".into(),
                gate: gate(c, &turn, None).unwrap().unwrap(),
                graph: bounds(c, &graph).unwrap(),
            };
            let args = json!({"affected_slice_ids":["a"],"explanation":"Fix A",
            "outcome":{"kind":"supplemental","slices":[declaration("a2")]}});
            let tx = c
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .unwrap();
            assert!(access.current(&tx, "{}").unwrap());
            assert!(!access.current(&tx, "other").unwrap());
            assert_eq!(access.submit(&tx, &args).unwrap()["state"], "holding");
            tx.commit().unwrap();
        }
        (mission, build, turn)
    }

    #[test]
    fn review_feedback_keeps_integrated_work_and_requires_a_fresh_review() {
        let mut c = Connection::open_in_memory().unwrap();
        let (mission, build, turn) = fixture(&mut c, false);
        let review = Uuid::new_v4().to_string();
        let attempt = Uuid::new_v4().to_string();
        let branch = format!("sakti/w/{mission}/{attempt}");
        let base = "a".repeat(40);
        let result = "b".repeat(40);
        let project: String = c
            .query_row(
                "SELECT project_id FROM build_members WHERE build_id=?",
                [&build],
                |row| row.get(0),
            )
            .unwrap();
        c.execute(
            "INSERT INTO slice_attempts VALUES(?1,'a',?2,?3,?4,?5,'/worker','dir','prepared',NULL)",
            params![build, project, attempt, base, branch],
        )
        .unwrap();
        c.execute_batch(
            "INSERT INTO lifecycle_worker_attempts
             SELECT attempt_id,build_id,slice_id,project_id,base_commit,branch,path,directory_id,
                    'completed',1,'full_access',NULL FROM slice_attempts;
             INSERT INTO lifecycle_current_workers
             SELECT build_id,slice_id,project_id,attempt_id FROM slice_attempts;
             INSERT INTO worker_control(attempt_id,selection_json) SELECT attempt_id,'{}' FROM slice_attempts;",
        ).unwrap();
        c.execute(
            "INSERT INTO lifecycle_completed_attempts VALUES(?,?)",
            params![attempt, result],
        )
        .unwrap();
        c.execute(
            "INSERT INTO lifecycle_integrations VALUES(?1,'a',?2,?3,?4,?5)",
            params![build, project, attempt, base, result],
        )
        .unwrap();
        let verdict = json!({"verdict":"passed","summary":"accepted"}).to_string();
        c.execute(
            "INSERT INTO lifecycle_reviews VALUES(?,?,1,'{}',?)",
            params![review, build, verdict],
        )
        .unwrap();
        c.execute(
            "UPDATE lifecycle_state SET phase='in_review',review_id=?1",
            [&review],
        )
        .unwrap();
        c.execute(
            "UPDATE leader_adjustment_messages SET phase='in_review',review_id=?1",
            [&review],
        )
        .unwrap();
        let (conversation, request): (String, String) = c
            .query_row(
                "SELECT conversation_id,request_id FROM leader_adjustment_messages",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let Lookup::Found(graph) = store::lookup(&c, &mission).unwrap() else {
            panic!()
        };
        let access = Access {
            mission: mission.clone(),
            conversation,
            turn: turn.clone(),
            request: request.clone(),
            original: "Fix A".into(),
            gate: gate(&c, &turn, None).unwrap().unwrap(),
            graph: bounds(&c, &graph).unwrap(),
        };
        let args = json!({"affected_slice_ids":["a"],"explanation":"Fix A",
        "outcome":{"kind":"supplemental","slices":[{
            "id":"a2","project_id":project,"title":"Correction","objective":"Fix A","depends_on":["a"]
        }]}});
        let tx = c
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        tx.execute(
            "INSERT INTO mission_merge_operations
             (operation_id,mission_id,request_id,build_id,review_id,authority,claimed_version,state)
             VALUES('merge',?1,'merge-request',?2,?3,'{}',1,'queued')",
            params![mission, build, review],
        )
        .unwrap();
        assert_eq!(
            access.submit(&tx, &args).unwrap()["error"],
            "stale_adjustment"
        );
        tx.rollback().unwrap();

        let tx = c
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        assert!(access.current(&tx, "{}").unwrap());
        assert_eq!(access.submit(&tx, &args).unwrap()["published_round"], 2);
        tx.commit().unwrap();

        let state: (String, u32, u64, Option<String>) = c
            .query_row(
                "SELECT phase,round,version,review_id FROM lifecycle_state",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(state, ("build".into(), 2, 2, None));
        let window: (u32, String, String) = c
            .query_row(
                "SELECT start_round,direction,request_id FROM verify_windows",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(window, (2, "Fix A".into(), request));
        assert_eq!(
            c.query_row(
                "SELECT verdict_json FROM lifecycle_reviews WHERE review_id=?",
                [&review],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
            verdict
        );
        let Lookup::Found(after) = store::lookup(&c, &mission).unwrap() else {
            panic!()
        };
        assert!(!after.slices[0].retired);
        assert_eq!(after.slices[2].declaration.depends_on, ["a"]);
        assert!(
            toolkit::observe(&c, &build, &after.slices[0])
                .unwrap()
                .integrated
        );
    }

    fn pump(c: &mut Connection) {
        let tx = c
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        advance(&tx).unwrap();
        tx.commit().unwrap();
    }

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn hold_reopens_parked_and_only_exact_resume_all_rebinds() {
        let temp =
            Scratch(std::env::temp_dir().join(format!("sakti-adjustment-{}", Uuid::new_v4())));
        fs::create_dir(&temp.0).unwrap();
        let path = temp.0.join("hold.sqlite3");
        let mut c = Connection::open(&path).unwrap();
        let (mission, build, turn) = fixture(&mut c, true);
        c.execute("UPDATE lifecycle_state SET resume_required=1,version=2", [])
            .unwrap();
        c.execute(
            "UPDATE specify_turns SET state='interrupted',error='host_interrupted'",
            [],
        )
        .unwrap();
        drop(c);
        let mut c = Connection::open(&path).unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        pump(&mut c);
        assert_eq!(receipt(&c, &turn).unwrap().unwrap().1["state"], "holding");
        assert_eq!(held(&c, &build).unwrap(), BTreeSet::from(["a".to_owned()]));
        let tx = c
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        tx.execute("UPDATE lifecycle_state SET resume_required=0,version=3", [])
            .unwrap();
        resumed(&tx, &build, 2).unwrap();
        tx.commit().unwrap();
        pump(&mut c);
        let applied = receipt(&c, &turn).unwrap().unwrap().1;
        assert_eq!(applied["state"], "applied");
        assert_eq!(applied["published_round"], 2);
        let Lookup::Found(graph) = store::lookup(&c, &mission).unwrap() else {
            panic!()
        };
        assert_eq!(graph.slices.len(), 3);
        assert!(graph.slices[0].retired);
        assert!(!graph.slices[1].retired);
        assert_eq!(graph.slices[2].declaration.id, "a2");
        pump(&mut c);
        assert_eq!(receipt(&c, &turn).unwrap().unwrap().1, applied);
    }

    #[test]
    fn changed_reservation_keeps_fence_instead_of_retargeting() {
        let mut c = Connection::open_in_memory().unwrap();
        let (mission, build, turn) = fixture(&mut c, true);
        let attempt = Uuid::new_v4().to_string();
        let replacement = format!("sakti/w/{mission}/{attempt}");
        c.execute(
            "INSERT INTO slice_attempts
             SELECT build_id,'a',project_id,?1,?2,?3,'/unclaimed',NULL,'preparing',NULL
             FROM build_members WHERE build_id=?4",
            params![attempt, "a".repeat(40), replacement, build],
        )
        .unwrap();
        pump(&mut c);
        assert_eq!(receipt(&c, &turn).unwrap().unwrap().1["state"], "stale");
        assert_eq!(held(&c, &build).unwrap(), BTreeSet::from(["a".to_owned()]));
        assert!(
            c.query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM lifecycle_rework)",
                [],
                |r| r.get::<_, bool>(0)
            )
            .unwrap()
        );
    }
}
