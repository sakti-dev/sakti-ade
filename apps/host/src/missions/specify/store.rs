use super::{Fault, ResultOf, STORE, context, references};
use crate::db;
use rusqlite::{Connection, OptionalExtension, Row, params};
use sakti_protocol::*;
use serde::de::DeserializeOwned;
use std::path::Path;

pub(super) fn connect(root: &Path) -> ResultOf<Connection> {
    db::open(root.join("host.sqlite3"), db::Policy::Delivery).map_err(Into::into)
}

pub(super) fn recover(c: &mut Connection) -> ResultOf<()> {
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // Never create missing historical tables or change user_version.
    for table in [
        "mission_delivery_gate",
        "specify_turns",
        "specify_revisions",
        "specify_revision_references",
        "specify_approvals",
        "specify_operations",
    ] {
        let _: u8 = tx.query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?",
            [table],
            |r| r.get(0),
        )?;
    }
    tx.execute_batch(include_str!("leader-continuity.sql"))?;
    tx.prepare(
        "SELECT turn_id,seal,checkpoint,position,continuity,witness FROM leader_session_turns",
    )?;
    tx.prepare("SELECT prior,successor FROM leader_recovery_successors")?;
    // Even a committed recovery reservation may have lost its owner. Startup is
    // not a second click and never launches a queued recovery successor.
    tx.execute(
        "UPDATE specify_turns SET state='interrupted',error='host_interrupted',
        dispatch_evidence='not_dispatched' WHERE state='queued' AND turn_id IN
        (SELECT successor FROM leader_recovery_successors)",
        [],
    )?;
    tx.execute("UPDATE specify_turns SET state='interrupted',error='host_interrupted',dispatch_evidence='dispatched' WHERE state='running'",[])?;
    tx.commit()?;
    Ok(())
}

pub(super) struct Gate {
    pub current: u32,
    pub approved: Option<u32>,
    build: Option<String>,
}
pub(super) fn gate(c: &Connection, m: &str) -> ResultOf<Option<Gate>> {
    Ok(c.query_row("SELECT spec_revision,approved_revision,build_id FROM mission_delivery_gate WHERE mission_id=?",[m],|r| Ok(Gate{current:r.get(0)?,approved:r.get(1)?,build:r.get(2)?})).optional()?)
}
pub(super) fn editable(c: &Connection, m: &str) -> ResultOf<u32> {
    match gate(c, m)? {
        Some(g) if g.build.is_some() => Err(Fault::Code("mission_not_in_specify")),
        value => Ok(value.map_or(0, |g| g.current)),
    }
}

// A Mission has at most one immutable Build. Its gate is set in the same
// transaction as authorization; lifecycle_state may follow later (Build, round 1).
// Never substitute a cached Mission.phase for this snapshot.
pub(super) enum Channel {
    Specify(u32),
    Delivery(Delivery),
    Unbound,
}

#[derive(serde::Serialize)]
pub(super) struct Delivery {
    build_id: String,
    revision: u32,
    pub(super) preparation: String,
    preparation_error: Option<String>,
    pub(super) phase: MissionPhase,
    round: u32,
    review_id: Option<String>,
    blocker: Option<String>,
    resume_required: bool,
}

impl Channel {
    pub(super) fn message_revision(&self) -> ResultOf<u32> {
        match self {
            Self::Specify(rev) => Ok(*rev),
            Self::Delivery(d) => Ok(d.revision),
            Self::Unbound => Err(Fault::Code("mission_not_in_specify")),
        }
    }
}

pub(super) fn channel(c: &Connection, mission: &str) -> ResultOf<Channel> {
    let Some(g) = gate(c, mission)? else {
        return Ok(Channel::Specify(0));
    };
    let Some(build) = g.build else {
        return Ok(Channel::Specify(g.current));
    };
    if g.approved != Some(g.current) || context::uuid(&build).ok().as_ref() != Some(&build) {
        return Ok(Channel::Unbound);
    }
    let row = c
        .query_row(
            "SELECT b.state,COALESCE(s.phase,'build'),COALESCE(s.round,1),
                    s.review_id,s.blocker,COALESCE(s.resume_required,0),b.error
             FROM build_authorizations b JOIN specify_approvals a USING(mission_id,revision)
             LEFT JOIN lifecycle_state s USING(build_id)
             WHERE b.mission_id=? AND b.build_id=? AND b.revision=?",
            params![mission, build, g.current],
            |r| {
                Ok(Delivery {
                    build_id: build.clone(),
                    revision: g.current,
                    preparation: r.get(0)?,
                    preparation_error: r.get(6)?,
                    phase: decode(1, &r.get::<_, String>(1)?, true)?,
                    round: r.get(2)?,
                    review_id: r.get(3)?,
                    blocker: r.get(4)?,
                    resume_required: r.get(5)?,
                })
            },
        )
        .optional()?;
    Ok(row.map_or(Channel::Unbound, Channel::Delivery))
}

pub(super) fn delivery_context(
    c: &Connection,
    m: &Mission,
    d: &Delivery,
    ports: &super::Ports,
    adjustment: bool,
) -> ResultOf<String> {
    let raw: String = c.query_row(
        "SELECT specification FROM build_authorizations
         WHERE mission_id=? AND build_id=? AND revision=?",
        params![m.mission_id, d.build_id, d.revision],
        |r| r.get(0),
    )?;
    let frozen: SpecificationRevision = serde_json::from_str(&raw)?;
    if frozen != revision(c, &m.mission_id, d.revision)? {
        return Err(STORE);
    }
    // Proposal base commits can differ from the reviewed Build. Do not
    // send locations, worktree paths or proposal pins as current evidence.
    let mut members = c.prepare(
        "SELECT project_id,base_branch,base_commit,state,error FROM build_members
         WHERE build_id=? ORDER BY project_id LIMIT 9",
    )?;
    let pins = members
        .query_map([&d.build_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if pins.len() != m.projects.len() || !(1..=8).contains(&pins.len()) {
        return Err(STORE);
    }
    let mut projects = Vec::new();
    for (id, branch, commit, state, error) in pins {
        let member = m
            .projects
            .iter()
            .find(|p| p.project_id == id)
            .ok_or(STORE)?;
        projects.push(serde_json::json!({
            "project_id": id, "name": member.name, "base_branch": branch, "base_commit": commit,
            "preparation":state, "preparation_error":error,
        }));
    }
    let graph = (ports.graph)(c, &m.mission_id, &d.build_id)?;
    // The latest completed review may belong to an earlier round. Label it;
    // never splice an active review's private input or running output into chat.
    let review = c
        .query_row(
            "SELECT review_id,round,verdict_json FROM lifecycle_reviews
             WHERE build_id=? AND round<=? AND verdict_json IS NOT NULL
             ORDER BY round DESC,rowid DESC LIMIT 1",
            params![d.build_id, d.round],
            |r| {
                let verdict: serde_json::Value = decode(2, &r.get::<_, String>(2)?, false)?;
                Ok(serde_json::json!({
                    "review_id": r.get::<_, String>(0)?, "round": r.get::<_, u32>(1)?,
                    "verdict": verdict,
                }))
            },
        )
        .optional()?;
    let merged = if d.phase == MissionPhase::Done {
        let mut stmt = c.prepare(
            "SELECT project_id,target_branch,reviewed_mission_commit,merged_commit,review_id
             FROM lifecycle_merged_projects WHERE build_id=?1 ORDER BY project_id",
        )?;
        stmt.query_map([&d.build_id], |row| {
            Ok(serde_json::json!({
                "project_id": row.get::<_, String>(0)?,
                "target_branch": row.get::<_, String>(1)?,
                "reviewed_commit": row.get::<_, String>(2)?,
                "merged_commit": row.get::<_, String>(3)?,
                "review_id": row.get::<_, String>(4)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    context::delivery(
        d,
        &frozen,
        &projects,
        &graph,
        review.as_ref(),
        &merged,
        adjustment,
    )
}

#[derive(Clone)]
pub(super) struct Op {
    pub id: String,
    pub mission: String,
    pub kind: &'static str,
    pub payload: String,
}
impl Op {
    pub fn replay(&self, c: &Connection) -> ResultOf<Option<String>> {
        let found = c.query_row("SELECT mission_id,kind,payload,result_key FROM specify_operations WHERE request_id=?",[&self.id],
            |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?))).optional()?;
        match found {
            Some((m, k, p, key))
                if m == self.mission
                    && k == self.kind
                    && (p == self.payload
                        || (k == "turn"
                            && serde_json::from_str::<serde_json::Value>(&p)
                                .ok()
                                .and_then(|v| v["leader_request"].as_str().map(str::to_owned))
                                .as_ref()
                                == Some(&self.payload))) =>
            {
                Ok(Some(key))
            }
            Some(_) => Err(Fault::Code("request_id_conflict")),
            None => Ok(None),
        }
    }
    pub fn record(&self, c: &Connection, key: &str) -> ResultOf<()> {
        c.execute("INSERT INTO specify_operations(request_id,mission_id,kind,payload,result_key) VALUES(?,?,?,?,?)",
            params![self.id,self.mission,self.kind,self.payload,key])?;
        Ok(())
    }
}

fn decode<T: DeserializeOwned>(col: usize, s: &str, quoted: bool) -> rusqlite::Result<T> {
    let out = if quoted {
        serde_json::from_value(serde_json::Value::String(s.to_owned()))
    } else {
        serde_json::from_str(s)
    };
    out.map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(col, rusqlite::types::Type::Text, Box::new(e))
    })
}
fn adjustments_installed(c: &Connection) -> rusqlite::Result<bool> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema
         WHERE type='table' AND name='leader_adjustment_messages')",
        [],
        |r| r.get(0),
    )
}

fn intervention_reply(c: &Connection, id: &str, mut reply: String) -> rusqlite::Result<String> {
    if !adjustments_installed(c)? {
        return Ok(reply);
    }
    let receipt = c
        .query_row(
            "SELECT state,published_round FROM leader_adjustments WHERE turn_id=?",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<u32>>(1)?)),
        )
        .optional()?;
    let note = match receipt {
        Some((state, _)) if state == "holding" =>
            "Affected Work Slices are held. Replacement work has not been published.".to_owned(),
        Some((state, Some(round))) if state == "applied" =>
            format!("Supplemental work was published in Build round {round}. It still needs to run and pass Verify."),
        Some((state, _)) if state == "approval_required" =>
            "Human approval is required to change pinned inputs. The approved revision is unchanged; resolve the scope change before delivery can proceed.".to_owned(),
        Some((state, _)) if state == "stale" =>
            "The adjustment no longer matches the Build or Worker attempts. The hold remains; inspect the current Work Slices before recovery.".to_owned(),
        _ => return Ok(reply),
    };
    let suffix = format!("\n\nHost adjustment {id}: {note}");
    let mut limit = (32768 - suffix.len()).min(reply.len());
    while !reply.is_char_boundary(limit) {
        limit -= 1;
    }
    reply.truncate(limit);
    reply.push_str(&suffix);
    Ok(reply)
}

const COLUMNS: &str = "turn_id,request_id,prompt,reply,state,error,selection";
fn map_turn(c: &Connection, r: &Row<'_>, observed: bool) -> rusqlite::Result<MissionTurn> {
    let turn_id: String = r.get(0)?;
    let status = decode(4, &r.get::<_, String>(4)?, true)?;
    let activity = if observed {
        db::activity::read(
            c,
            db::activity::Scope::Specify,
            &turn_id,
            status == MissionTurnStatus::Running,
        )?
    } else {
        None
    };
    let assistant_text = intervention_reply(c, &turn_id, r.get(3)?)?;
    Ok(MissionTurn {
        turn_id,
        request_id: Some(r.get(1)?),
        origin: MissionTurnOrigin::Message,
        user_text: r.get(2)?,
        assistant_text,
        status,
        activity,
        error_code: r
            .get::<_, Option<String>>(5)?
            .map(|s| decode(5, &s, true))
            .transpose()?,
        selection: decode(6, &r.get::<_, String>(6)?, false)?,
    })
}
pub(super) fn turn(c: &Connection, m: &str, id: &str) -> ResultOf<MissionTurn> {
    let observed = db::activity::installed(c)?;
    c.query_row(
        &format!("SELECT {COLUMNS} FROM specify_turns WHERE mission_id=? AND turn_id=?"),
        [m, id],
        |row| map_turn(c, row, observed),
    )
    .optional()?
    .ok_or(Fault::Code("turn_not_found"))
}
pub(super) fn latest_selection(c: &Connection, m: &Mission) -> ResultOf<AgentSelection> {
    Ok(c.query_row(
        "SELECT selection FROM specify_turns WHERE mission_id=? ORDER BY seq DESC LIMIT 1",
        [&m.mission_id],
        |r| decode(0, &r.get::<_, String>(0)?, false),
    )
    .optional()?
    .unwrap_or_else(|| m.leader_selection.clone()))
}
pub(super) fn conversation(c: &Connection, m: &Mission) -> ResultOf<MissionConversation> {
    // The DTO has no cursor. Return newest whole turns within the snapshot budget plus the legacy origin.
    let mut st = c.prepare(&format!(
        "SELECT {COLUMNS} FROM specify_turns WHERE mission_id=?1 AND NOT EXISTS (SELECT 1 FROM specify_operations o WHERE o.kind='turn' AND o.result_key=specify_turns.turn_id AND json_extract(o.payload,'$.source')='kickoff') ORDER BY seq DESC LIMIT 256"
    ))?;
    let mut turns = Vec::new();
    let mut bytes = 0;
    let observed = db::activity::installed(c)?;
    for row in st.query_map([&m.mission_id], |row| map_turn(c, row, observed))? {
        let t = row?;
        bytes += serde_json::to_vec(&t)?.len();
        if bytes > 1024 * 1024 {
            break;
        }
        turns.push(t);
    }
    let default_selection = turns
        .first()
        .map(|t| t.selection.clone())
        .unwrap_or_else(|| m.leader_selection.clone());
    let mut initial = context::initial(m);
    if c.query_row(
        "SELECT EXISTS(SELECT 1 FROM specify_turns
         WHERE mission_id=? AND turn_id=? AND state='cancelled')",
        params![m.mission_id, m.leader_attempt.attempt_id],
        |r| r.get::<_, bool>(0),
    )? {
        let stopped = turn(c, &m.mission_id, &m.leader_attempt.attempt_id)?;
        initial.assistant_text = stopped.assistant_text;
        initial.status = stopped.status;
        initial.error_code = stopped.error_code;
    }
    turns.push(initial);
    turns.reverse();
    Ok(MissionConversation {
        mission_id: m.mission_id.clone(),
        conversation_id: m.conversation_id.clone(),
        can_message_leader: channel(c, &m.mission_id)?.message_revision().is_ok(),
        default_selection,
        turns,
    })
}
pub(super) fn history(
    c: &Connection,
    m: &Mission,
    before: &str,
) -> ResultOf<Vec<sakti_runtime_contract::ContextExchange>> {
    use sakti_runtime_contract::ContextExchange;
    let mut st=c.prepare("SELECT prompt,reply FROM specify_turns WHERE mission_id=? AND state='completed' AND seq<(SELECT seq FROM specify_turns WHERE turn_id=?) ORDER BY seq DESC")?;
    let rows = st.query_map(params![m.mission_id, before], |r| {
        Ok(ContextExchange {
            user: r.get(0)?,
            assistant: r.get(1)?,
        })
    })?;
    let first = context::initial(m);
    let recorded: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM specify_turns WHERE mission_id=? AND turn_id=?)",
        params![m.mission_id, m.leader_attempt.attempt_id],
        |r| r.get(0),
    )?;
    let first = (!recorded && first.status == MissionTurnStatus::Completed).then_some(Ok(
        ContextExchange {
            user: first.user_text,
            assistant: first.assistant_text,
        },
    ));
    let mut history = Vec::new();
    let mut bytes = 0usize;
    for r in rows.chain(first) {
        let exchange = r?;
        bytes += exchange.user.len() + exchange.assistant.len();
        if bytes > 65536 {
            break;
        }
        history.push(exchange);
    }
    history.reverse();
    Ok(history)
}
pub(super) fn idle(c: &Connection, m: &Mission) -> ResultOf<()> {
    let busy:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM specify_turns WHERE mission_id=? AND state IN ('queued','running'))",[&m.mission_id],|r|r.get(0))?;
    // In the joined service this also serializes against a lease acquired by the old retry router.
    let has_legacy: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='mission_attempts')",
        [],
        |r| r.get(0),
    )?;
    let legacy=has_legacy && c.query_row("SELECT EXISTS(SELECT 1 FROM mission_attempts WHERE mission_id=? AND state IN ('queued','running'))",[&m.mission_id],|r|r.get::<_,bool>(0))?;
    if busy
        || legacy
        || matches!(
            m.leader_attempt.status,
            LeaderAttemptStatus::Queued | LeaderAttemptStatus::Running
        )
    {
        return Err(Fault::Code("conversation_busy"));
    }
    Ok(())
}
pub(super) fn accept(
    c: &Connection,
    m: &Mission,
    op: &Op,
    req: &SubmitMissionTurn,
    selection: &AgentSelection,
) -> ResultOf<(bool, MissionTurn)> {
    if let Some(id) = op.replay(c)? {
        return Ok((false, turn(c, &op.mission, &id)?));
    }
    // BEGIN IMMEDIATE covers replay, both gate reads, idle, append and receipt.
    let rev = channel(c, &op.mission)?.message_revision()?;
    idle(c, m)?;
    let id = uuid::Uuid::new_v4().to_string();
    c.execute("INSERT INTO specify_turns(turn_id,mission_id,request_id,prompt,selection,revision_at_submit,state) VALUES(?,?,?,?,?,?,'queued')",params![id,op.mission,op.id,req.text,serde_json::to_string(selection)?,rev])?;
    if let Some(build) = &req.recovery_build_id
        && c.execute(
            "INSERT INTO leader_build_recovery
             SELECT ?1,b.build_id,(SELECT count(*) FROM build_operations WHERE build_id=b.build_id)
             FROM build_authorizations b JOIN mission_delivery_gate g USING(build_id,mission_id)
             LEFT JOIN lifecycle_state s USING(build_id)
             WHERE b.mission_id=?2 AND b.build_id=?3 AND b.state IN ('failed','interrupted')
               AND b.revision=g.spec_revision AND b.revision=g.approved_revision
               AND coalesce(s.phase,'build')='build'",
            params![id, op.mission, build],
        )? != 1
    {
        return Err(Fault::Code("build_recovery_stale"));
    }
    Op {
        payload: super::unified::tagged(
            &op.payload,
            "human",
            &super::unified::stamp(c, &m.mission_id)?,
        ),
        ..op.clone()
    }
    .record(c, &id)?;
    if adjustments_installed(c)? {
        // Capture eligibility at human submit, not by classifying later prose
        // or silently upgrading a queued Specify turn when Build starts.
        c.execute(
            "INSERT INTO leader_adjustment_messages
             SELECT ?1,b.mission_id,a.conversation_id,?2,b.build_id,b.revision,
                    l.phase,l.round,l.version,l.review_id
               FROM mission_approvals a JOIN build_authorizations b USING(mission_id)
               JOIN mission_delivery_gate g USING(build_id,mission_id)
               JOIN lifecycle_state l USING(build_id)
              WHERE a.mission_id=?3 AND a.conversation_id=?4 AND b.revision=?5
                AND b.state='ready' AND b.revision=g.spec_revision AND b.revision=g.approved_revision
                AND l.resume_required=0 AND l.blocker IS NULL
                AND ((l.phase='build' AND l.review_id IS NULL)
                     OR (l.phase IN ('verify','in_review') AND l.review_id IS NOT NULL))",
            params![id, op.id, op.mission, m.conversation_id, rev],
        )?;
    }
    Ok((true, turn(c, &op.mission, &id)?))
}
pub(super) fn cancel(c: &Connection, op: &Op, id: &str, legacy: &str) -> ResultOf<MissionTurn> {
    if let Some(key) = op.replay(c)? {
        return turn(c, &op.mission, &key);
    }
    if id == legacy {
        return Err(Fault::Code("turn_conflict"));
    }
    let t = turn(c, &op.mission, id)?;
    match t.status {
        MissionTurnStatus::Queued => {
            c.execute("UPDATE specify_turns SET cancel_requested=1,state='cancelled',error='user_cancelled',dispatch_evidence='not_dispatched' WHERE turn_id=?",[id])?;
        }
        MissionTurnStatus::Running => {
            c.execute(
                "UPDATE specify_turns SET cancel_requested=1 WHERE turn_id=?",
                [id],
            )?;
        }
        _ => return Err(Fault::Code("turn_conflict")),
    }
    op.record(c, id)?;
    turn(c, &op.mission, id)
}

pub(super) fn check_leader(
    c: &Connection,
    mission: &str,
    turn: &str,
    selection: &AgentSelection,
    expected: u32,
) -> ResultOf<()> {
    let active: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM specify_turns
         WHERE mission_id=? AND turn_id=? AND selection=? AND revision_at_submit=?
           AND state='running' AND cancel_requested=0)",
        params![mission, turn, serde_json::to_string(selection)?, expected],
        |r| r.get(0),
    )?;
    active.then_some(()).ok_or(Fault::Code("turn_conflict"))
}

// Called only inside the turn's IMMEDIATE completion transaction. A rejected
// or stale proposal must neither erase the reply nor leave a partial revision.
pub(super) fn publish_references(
    c: &Connection,
    mission: &str,
    turn: &str,
    selection: &AgentSelection,
    candidate: ResultOf<references::Captured>,
) -> ResultOf<Option<SpecificationRevision>> {
    c.execute_batch("SAVEPOINT leader_references")?;
    let saved = candidate.and_then(|p| p.save_leader(c, mission, turn, selection));
    let (revision, notice) = match saved {
        Ok((revision, notice)) => (Some(revision), notice),
        Err(e) => {
            c.execute_batch("ROLLBACK TO leader_references")?;
            tracing::info!(reason = e.code(), "Specify references not saved");
            (
                None,
                "\n\nHost: Reference proposal not saved. Check the current revision and selections."
                    .into(),
            )
        }
    };
    c.execute_batch("RELEASE leader_references")?;
    // Never truncate a reply or a path. If the transcript is already full,
    // the exact revision and sources remain available via the preview API.
    c.execute(
        "UPDATE specify_turns SET reply=reply || ?1 WHERE mission_id=?2 AND turn_id=?3
         AND state='running' AND length(CAST(reply || ?1 AS BLOB)) <= 32768",
        params![notice, mission, turn],
    )?;
    Ok(revision)
}

pub(super) fn revision(c: &Connection, m: &str, n: u32) -> ResultOf<SpecificationRevision> {
    c.query_row("SELECT origin,source_turn_id,content FROM specify_revisions WHERE mission_id=? AND revision=?",params![m,n],|r| {
        Ok(SpecificationRevision{mission_id:m.to_owned(),revision:n,origin:decode(0,&r.get::<_,String>(0)?,true)?,source_turn_id:r.get(1)?,content:decode(2,&r.get::<_,String>(2)?,false)?})
    }).optional()?.ok_or(Fault::Code("specification_not_found"))
}
pub(super) fn specification(c: &Connection, m: &str) -> ResultOf<MissionSpecification> {
    let g = gate(c, m)?;
    Ok(MissionSpecification {
        mission_id: m.to_owned(),
        current: g.as_ref().map(|g| revision(c, m, g.current)).transpose()?,
        approved_revision: g.and_then(|g| g.approved),
    })
}
pub(super) fn replay_revision(c: &Connection, op: &Op) -> ResultOf<Option<SpecificationRevision>> {
    op.replay(c)?
        .map(|k| revision(c, &op.mission, k.parse().map_err(|_| STORE)?))
        .transpose()
}
pub(super) fn save(
    c: &Connection,
    m: &str,
    expected: u32,
    content: &SpecificationContent,
    op: Option<&Op>,
    source: Option<&str>,
) -> ResultOf<(bool, SpecificationRevision)> {
    let (created, revision) = insert_revision(c, m, expected, content, op, source)?;
    if created && expected != 0 {
        references::inherit(c, m, expected, revision.revision)?;
    }
    Ok((created, revision))
}

pub(super) fn check_expected(c: &Connection, m: &str, expected: u32) -> ResultOf<()> {
    if editable(c, m)? != expected {
        return Err(Fault::Stale(Box::new(specification(c, m)?)));
    }
    Ok(())
}

// Both save paths hold the immediate transaction through reference insertion.
// Markdown-only saves inherit; explicit human and Leader selections replace.
pub(super) fn insert_revision(
    c: &Connection,
    m: &str,
    expected: u32,
    content: &SpecificationContent,
    op: Option<&Op>,
    source: Option<&str>,
) -> ResultOf<(bool, SpecificationRevision)> {
    if let Some(op) = op
        && let Some(r) = replay_revision(c, op)?
    {
        return Ok((false, r));
    }
    check_expected(c, m, expected)?;
    let cur = expected;
    let n = cur
        .checked_add(1)
        .ok_or(Fault::Code("revision_exhausted"))?;
    c.execute("INSERT INTO specify_revisions(mission_id,revision,origin,source_turn_id,content) VALUES(?,?,?,?,?)",
        params![m,n,if source.is_some() {"leader"} else {"user"},source,serde_json::to_string(content)?])?;
    if cur==0 {
        c.execute("INSERT INTO mission_delivery_gate(mission_id,spec_revision) VALUES(?,?)",params![m,n])?;
    } else if c.execute("UPDATE mission_delivery_gate SET spec_revision=? WHERE mission_id=? AND spec_revision=? AND build_id IS NULL",params![n,m,cur])?!=1 {return Err(STORE);}
    if let Some(op) = op {
        op.record(c, &n.to_string())?;
    }
    Ok((true, revision(c, m, n)?))
}
pub(super) fn approve(c: &Connection, op: &Op, n: u32) -> ResultOf<SpecificationRevision> {
    if let Some(r) = replay_revision(c, op)? {
        return Ok(r);
    }
    let m = &op.mission;
    if editable(c, m)? != n {
        return Err(Fault::Stale(Box::new(specification(c, m)?)));
    }
    let r = revision(c, m, n)?;
    // Approval can only seal the same, still-valid bytes the preview returned.
    references::load(c, m, n)?;
    c.execute(
        "INSERT OR IGNORE INTO specify_approvals(mission_id,revision) VALUES(?,?)",
        params![m, n],
    )?;
    if c.execute("UPDATE mission_delivery_gate SET approved_revision=? WHERE mission_id=? AND spec_revision=? AND build_id IS NULL",params![n,m,n])?!=1 {return Err(STORE);}
    op.record(c, &n.to_string())?;
    Ok(r)
}
