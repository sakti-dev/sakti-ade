use super::{Code, Res, STORE, conflict};
use crate::{db, lifecycle_contract::PermissionMode};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use sakti_protocol::{
    AgentSelection, ApprovalResult, ApproveMissionProposal, Exploration, LeaderAttempt, Mission,
    MissionPhase, MissionProposal, ProposalConflictCode, ProposalStatus,
};
use serde::{Serialize, de::DeserializeOwned};
use std::path::Path;
use uuid::Uuid;

pub(super) fn uuid() -> String {
    Uuid::new_v4().to_string()
}

pub(super) fn connect(path: &Path) -> Res<Connection> {
    db::open(path, db::Policy::ApprovalOrLifecycle).map_err(Into::into)
}

fn json<T: Serialize + ?Sized>(v: &T) -> Res<String> {
    serde_json::to_string(v).map_err(|_| STORE)
}

fn parse<T: DeserializeOwned>(v: String) -> Res<T> {
    serde_json::from_str(&v).map_err(|_| STORE)
}

fn label<T: Serialize>(value: &T) -> Res<String> {
    serde_json::to_value(value)
        .map_err(|_| STORE)?
        .as_str()
        .map(str::to_owned)
        .ok_or(STORE)
}

fn enum_value<T: DeserializeOwned>(s: String) -> Res<T> {
    serde_json::from_value(serde_json::Value::String(s)).map_err(|_| STORE)
}

#[derive(Clone)]
pub(super) struct Operation {
    id: String,
    kind: &'static str,
    target: String,
    payload: String,
}

impl Operation {
    pub(super) fn new<T: Serialize>(
        id: &str,
        kind: &'static str,
        target: &str,
        req: &T,
    ) -> Res<Self> {
        Ok(Self {
            id: id.to_owned(),
            kind,
            target: target.to_owned(),
            payload: json(req)?,
        })
    }

    pub(super) fn replay(&self, c: &Connection) -> Res<Option<String>> {
        let previous = c.query_row("SELECT operation,target,payload,result_id FROM mission_operations WHERE request_id=?1",
            [&self.id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_,
                    String>(3)?))).optional()?;
        match previous {
            None => Ok(None),
            Some((route, target, payload, result))
                if route == self.kind && target == self.target && payload == self.payload =>
            {
                Ok(Some(result))
            }
            _ => Err(Code("request_id_conflict")),
        }
    }

    pub(super) fn proposal(&self, c: &Connection) -> Res<Option<MissionProposal>> {
        self.replay(c)?.map(|id| proposal(c, &id)).transpose()
    }

    pub(super) fn record(&self, c: &Transaction<'_>, id: &str) -> Res<()> {
        c.execute("INSERT INTO mission_operations(request_id,operation,target,payload,result_id) VALUES(?1,?2,?3,?4,?5)",
            params![self.id, self.kind, self.target, self.payload, id])?;
        Ok(())
    }
}

pub(super) fn by_origin(c: &Connection, id: &str) -> Res<Option<MissionProposal>> {
    c.query_row(
        "SELECT proposal_id FROM mission_proposals WHERE origin_id=?1",
        [id],
        |r| r.get::<_, String>(0),
    )
    .optional()?
    .map(|v| proposal(c, &v))
    .transpose()
}

pub(super) fn proposal(c: &Connection, id: &str) -> Res<MissionProposal> {
    let (raw,
        mission_id) = c.query_row("SELECT r.draft_json,a.mission_id FROM mission_proposals p JOIN mission_revisions r ON (p.proposal_id,p.current_revision)=(r.proposal_id,r.revision) LEFT JOIN mission_approvals a ON a.proposal_id=p.proposal_id WHERE p.proposal_id=?1",
        [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_,
                Option<String>>(1)?))).optional()?.ok_or(Code("proposal_not_found"))?;
    let mut p: MissionProposal = parse(raw)?;
    if mission_id.is_some() {
        p.status = ProposalStatus::Approved;
        p.mission_id = mission_id;
    }
    Ok(p)
}

fn snapshot(c: &Transaction<'_>, p: &MissionProposal, evidence: &[Exploration]) -> Res<()> {
    c.execute("INSERT INTO mission_revisions(proposal_id,revision,draft_json,evidence_json) VALUES(?1,?2,?3,?4)",
        params![p.proposal_id, p.revision, json(p)?, json(evidence)?])?;
    Ok(())
}

pub(super) fn insert_proposal(
    c: &Transaction<'_>,
    p: &MissionProposal,
    evidence: &[Exploration],
) -> Res<()> {
    c.execute(
        "INSERT INTO mission_proposals(proposal_id,origin_id,current_revision) VALUES(?1,?2,1)",
        params![p.proposal_id, p.origin_request_id],
    )?;
    snapshot(c, p, evidence)
}

pub(super) fn revise(
    c: &Transaction<'_>,
    p: &MissionProposal,
    evidence: &[Exploration],
) -> Res<()> {
    snapshot(c, p, evidence)?;
    c.execute(
        "UPDATE mission_proposals SET current_revision=?2 WHERE proposal_id=?1",
        params![p.proposal_id, p.revision],
    )?;
    Ok(())
}

pub(super) fn editable(p: &MissionProposal, revision: u32) -> Res<()> {
    if p.status == ProposalStatus::Approved {
        return Err(conflict(ProposalConflictCode::ProposalApproved, p, vec![]));
    }
    if p.revision != revision {
        return Err(conflict(ProposalConflictCode::StaleRevision, p, vec![]));
    }
    Ok(())
}

pub(super) fn approval_state(
    c: &Connection,
    id: &str,
    review: &ApproveMissionProposal,
    permission_mode: Option<PermissionMode>,
) -> Res<(MissionProposal, Option<Mission>)> {
    let p = proposal(c, id)?;
    if let Some(mid) = &p.mission_id {
        let m = mission(c, mid)?;
        if m.leader_selection != review.leader_selection
            || (permission_mode.is_some()
                && db::mission_permissions::initial_mode(c, mid)?
                    != permission_mode.as_ref().map(label).transpose()?)
        {
            return Err(Code("request_id_conflict"));
        }
        if m.proposal_revision != review.revision {
            return Err(conflict(ProposalConflictCode::StaleRevision, &p, vec![]));
        }
        return Ok((p, Some(m)));
    }
    editable(&p, review.revision)?;
    Ok((p, None))
}

pub(super) fn approve(
    c: &Transaction<'_>,
    mut p: MissionProposal,
    s: AgentSelection,
    permission_mode: Option<PermissionMode>,
) -> Res<ApprovalResult> {
    let id = uuid();
    c.execute("INSERT INTO mission_approvals(mission_id,proposal_id,revision,conversation_id,brief_json,selection_json) VALUES(?1,?2,?3,?4,?5,?6)",
        params![id, p.proposal_id, p.revision, uuid(), json(&p.brief)?, json(&s)?])?;
    for (i, project) in p.projects.iter().enumerate() {
        c.execute("INSERT INTO mission_members(mission_id,ordinal,project_id,project_json) VALUES(?1,?2,?3,?4)",
            params![id, i as i64, project.project_id, json(project)?])?;
    }
    if let Some(mode) = permission_mode {
        c.execute(
            "INSERT INTO mission_permission_modes(mission_id,mode) VALUES(?,?)",
            params![id, label(&mode)?],
        )?;
    }
    enqueue(c, &id)?;
    let m = mission(c, &id)?;
    p.mission_id = Some(id);
    p.status = ProposalStatus::Approved;
    Ok(ApprovalResult {
        proposal: p,
        mission: m,
    })
}

pub(super) fn enqueue(c: &Transaction<'_>, id: &str) -> Res<()> {
    c.execute(
        "INSERT INTO mission_attempts(attempt_id,mission_id,state) VALUES(?1,?2,'queued')",
        params![uuid(), id],
    )?;
    Ok(())
}

pub(super) fn mission(c: &Connection, id: &str) -> Res<Mission> {
    let (proposal_id, proposal_revision, conversation_id, brief, selection): (String, u32, String,
        String,
        String) = c.query_row("SELECT proposal_id,revision,conversation_id,brief_json,selection_json FROM mission_approvals WHERE mission_id=?1",
        [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?,
                r.get(4)?))).optional()?.ok_or(Code("mission_not_found"))?;
    let mut stmt =
        c.prepare("SELECT project_json FROM mission_members WHERE mission_id=?1 ORDER BY ordinal")?;
    let projects = stmt
        .query_map([id], |r| r.get::<_, String>(0))?
        .map(|raw| parse(raw?))
        .collect::<Res<Vec<_>>>()?;
    let (attempt_id, status, assistant_text, error): (String, String, String,
        Option<String>) = c.query_row("SELECT attempt_id,state,reply,error_code FROM mission_attempts WHERE mission_id=?1 ORDER BY sequence DESC LIMIT 1",
        [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    let authorized: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM mission_delivery_gate
         WHERE mission_id=? AND build_id IS NOT NULL)",
        [id],
        |row| row.get(0),
    )?;
    let phase = if !authorized {
        MissionPhase::Specify
    } else if c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='lifecycle_state' AND type='table')",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        c.query_row(
            "SELECT s.phase FROM mission_delivery_gate g JOIN lifecycle_state s USING(build_id)
             WHERE g.mission_id=?",
            [id],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .map(enum_value)
        .transpose()?
        .unwrap_or(MissionPhase::Build)
    } else {
        MissionPhase::Build
    };
    Ok(Mission {
        mission_id: id.to_owned(),
        conversation_id,
        proposal_id,
        proposal_revision,
        phase,
        brief: parse(brief)?,
        projects,
        leader_selection: parse(selection)?,
        leader_attempt: LeaderAttempt {
            attempt_id,
            status: enum_value(status)?,
            assistant_text,
            error_code: error.map(enum_value).transpose()?,
        },
    })
}

pub(super) fn claim(c: &Transaction<'_>) -> Res<Option<Mission>> {
    let row = c.query_row("SELECT attempt_id,mission_id FROM mission_attempts WHERE state='queued' ORDER BY sequence LIMIT 1",
        [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).optional()?;
    let Some((attempt, id)) = row else {
        return Ok(None);
    };
    c.execute(
        "UPDATE mission_attempts SET state='running' WHERE attempt_id=?1 AND state='queued'",
        [attempt],
    )?;
    Ok(Some(mission(c, &id)?))
}

pub(super) fn finish(c: &Transaction<'_>, a: &LeaderAttempt) -> Res<()> {
    let changed = c.execute("UPDATE mission_attempts SET state=?2,reply=?3,error_code=?4 WHERE attempt_id=?1 AND state='running'",
        params![a.attempt_id, label(&a.status)?, a.assistant_text,
            a.error_code.as_ref().map(label).transpose()?])?;
    if changed != 1 {
        return Err(STORE);
    }
    Ok(())
}
