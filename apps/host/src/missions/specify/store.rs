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
    // No schema creation, no user_version changes. Fail closed on incomplete migration.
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
            Some((m, k, p, key)) if m == self.mission && k == self.kind && p == self.payload => {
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
    Ok(MissionTurn {
        turn_id,
        request_id: Some(r.get(1)?),
        origin: MissionTurnOrigin::Message,
        user_text: r.get(2)?,
        assistant_text: r.get(3)?,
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
        "SELECT {COLUMNS} FROM specify_turns WHERE mission_id=? ORDER BY seq DESC LIMIT 256"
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
    turns.push(context::initial(m));
    turns.reverse();
    Ok(MissionConversation {
        mission_id: m.mission_id.clone(),
        conversation_id: m.conversation_id.clone(),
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
    let first = (first.status == MissionTurnStatus::Completed).then_some(Ok(ContextExchange {
        user: first.user_text,
        assistant: first.assistant_text,
    }));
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
    let rev = editable(c, &op.mission)?;
    idle(c, m)?;
    let id = uuid::Uuid::new_v4().to_string();
    c.execute("INSERT INTO specify_turns(turn_id,mission_id,request_id,prompt,selection,revision_at_submit,state) VALUES(?,?,?,?,?,?,'queued')",params![id,op.mission,op.id,req.text,serde_json::to_string(selection)?,rev])?;
    op.record(c, &id)?;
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
