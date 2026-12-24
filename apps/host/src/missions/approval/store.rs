use super::{Code, Res, STORE, conflict};
use crate::{db, lifecycle_contract::PermissionMode};
use reylo::sqlx::{self, SqliteConnection};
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

pub(super) async fn connect(path: &Path) -> Res<SqliteConnection> {
    db::connect_sqlite(path, db::Policy::ApprovalOrLifecycle)
        .await
        .map_err(Into::into)
}

fn json<T: Serialize + ?Sized>(v: &T) -> Res<String> {
    serde_json::to_string(v).map_err(|_| STORE)
}

fn parse<T: DeserializeOwned>(v: String) -> Res<T> {
    serde_json::from_str(&v).map_err(|_| STORE)
}

pub(super) fn label<T: Serialize>(value: &T) -> Res<String> {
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

    pub(super) async fn replay(&self, c: &mut SqliteConnection) -> Res<Option<String>> {
        let previous: Option<(String, String, String, String)> = sqlx::query_as(
            "SELECT operation,target,payload,result_id FROM mission_operations WHERE request_id=?1",
        )
        .bind(&self.id)
        .fetch_optional(c)
        .await?;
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

    pub(super) async fn proposal(&self, c: &mut SqliteConnection) -> Res<Option<MissionProposal>> {
        match self.replay(c).await? {
            Some(id) => proposal(c, &id).await.map(Some),
            None => Ok(None),
        }
    }

    pub(super) async fn record(&self, c: &mut SqliteConnection, id: &str) -> Res<()> {
        sqlx::query("INSERT INTO mission_operations(request_id,operation,target,payload,result_id) VALUES(?1,?2,?3,?4,?5)")
            .bind(&self.id)
            .bind(self.kind)
            .bind(&self.target)
            .bind(&self.payload)
            .bind(id)
            .execute(c)
            .await?;
        Ok(())
    }
}

pub(super) async fn by_origin(c: &mut SqliteConnection, id: &str) -> Res<Option<MissionProposal>> {
    let v: Option<String> =
        sqlx::query_scalar("SELECT proposal_id FROM mission_proposals WHERE origin_id=?1")
            .bind(id)
            .fetch_optional(&mut *c)
            .await?;
    match v {
        Some(id) => proposal(c, &id).await.map(Some),
        None => Ok(None),
    }
}

pub(super) async fn proposal(c: &mut SqliteConnection, id: &str) -> Res<MissionProposal> {
    let (raw, mission_id): (String, Option<String>) = sqlx::query_as(
        "SELECT r.draft_json,a.mission_id FROM mission_proposals p
         JOIN mission_revisions r ON (p.proposal_id,p.current_revision)=(r.proposal_id,r.revision)
         LEFT JOIN mission_approvals a ON a.proposal_id=p.proposal_id WHERE p.proposal_id=?1",
    )
    .bind(id)
    .fetch_optional(c)
    .await?
    .ok_or(Code("proposal_not_found"))?;
    let mut p: MissionProposal = parse(raw)?;
    if mission_id.is_some() {
        p.status = ProposalStatus::Approved;
        p.mission_id = mission_id;
    }
    Ok(p)
}

async fn snapshot(
    c: &mut SqliteConnection,
    p: &MissionProposal,
    evidence: &[Exploration],
) -> Res<()> {
    sqlx::query("INSERT INTO mission_revisions(proposal_id,revision,draft_json,evidence_json) VALUES(?1,?2,?3,?4)")
        .bind(&p.proposal_id)
        .bind(p.revision)
        .bind(json(p)?)
        .bind(json(evidence)?)
        .execute(&mut *c)
        .await?;
    if !p.brief.explore_worker_ids.is_empty() {
        let projects = p
            .projects
            .iter()
            .map(|project| project.project_id.as_str())
            .collect::<Vec<_>>();
        for worker in &p.brief.explore_worker_ids {
            let attempt = crate::db::explore_reports::completed_attempt(c, worker, &projects)
                .await?
                .ok_or(Code("explore_report_unavailable"))?;
            sqlx::query(
                "INSERT INTO proposal_explore_reports(proposal_id,revision,worker_id,attempt_id)
                 VALUES(?,?,?,?)",
            )
            .bind(&p.proposal_id)
            .bind(p.revision)
            .bind(worker)
            .bind(attempt)
            .execute(&mut *c)
            .await?;
        }
    }
    Ok(())
}

pub(super) async fn insert_proposal(
    c: &mut SqliteConnection,
    p: &MissionProposal,
    evidence: &[Exploration],
) -> Res<()> {
    sqlx::query(
        "INSERT INTO mission_proposals(proposal_id,origin_id,current_revision) VALUES(?1,?2,1)",
    )
    .bind(&p.proposal_id)
    .bind(&p.origin_request_id)
    .execute(&mut *c)
    .await?;
    snapshot(c, p, evidence).await
}

pub(super) async fn revise(
    c: &mut SqliteConnection,
    p: &MissionProposal,
    evidence: &[Exploration],
) -> Res<()> {
    snapshot(c, p, evidence).await?;
    sqlx::query("UPDATE mission_proposals SET current_revision=?2 WHERE proposal_id=?1")
        .bind(&p.proposal_id)
        .bind(p.revision)
        .execute(c)
        .await?;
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

pub(super) async fn approval_state(
    c: &mut SqliteConnection,
    id: &str,
    review: &ApproveMissionProposal,
    permission_mode: Option<PermissionMode>,
) -> Res<(MissionProposal, Option<Mission>)> {
    let p = proposal(c, id).await?;
    if let Some(mid) = &p.mission_id {
        let m = mission(c, mid).await?;
        if m.leader_selection != review.leader_selection
            || (permission_mode.is_some()
                && db::mission_permissions::initial_mode_sqlx(c, mid).await?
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

pub(super) async fn approve(
    c: &mut SqliteConnection,
    mut p: MissionProposal,
    s: AgentSelection,
    permission_mode: Option<PermissionMode>,
) -> Res<ApprovalResult> {
    let id = uuid();
    sqlx::query("INSERT INTO mission_approvals(mission_id,proposal_id,revision,conversation_id,brief_json,selection_json) VALUES(?1,?2,?3,?4,?5,?6)")
        .bind(&id)
        .bind(&p.proposal_id)
        .bind(p.revision)
        .bind(uuid())
        .bind(json(&p.brief)?)
        .bind(json(&s)?)
        .execute(&mut *c)
        .await?;
    for (i, project) in p.projects.iter().enumerate() {
        sqlx::query("INSERT INTO mission_members(mission_id,ordinal,project_id,project_json) VALUES(?1,?2,?3,?4)")
            .bind(&id)
            .bind(i as i64)
            .bind(&project.project_id)
            .bind(json(project)?)
            .execute(&mut *c)
            .await?;
    }
    if let Some(mode) = permission_mode {
        sqlx::query("INSERT INTO mission_permission_modes(mission_id,mode) VALUES(?,?)")
            .bind(&id)
            .bind(label(&mode)?)
            .execute(&mut *c)
            .await?;
    }
    if !p.brief.explore_worker_ids.is_empty() {
        let linked = sqlx::query(
            "INSERT INTO mission_explore_reports(mission_id,worker_id,attempt_id)
             SELECT ?1,worker_id,attempt_id FROM proposal_explore_reports
             WHERE proposal_id=?2 AND revision=?3",
        )
        .bind(&id)
        .bind(&p.proposal_id)
        .bind(p.revision)
        .execute(&mut *c)
        .await?
        .rows_affected();
        if linked != p.brief.explore_worker_ids.len() as u64 {
            return Err(Code("explore_report_unavailable"));
        }
    }
    enqueue(c, &id).await?;
    let m = mission(c, &id).await?;
    p.mission_id = Some(id);
    p.status = ProposalStatus::Approved;
    Ok(ApprovalResult {
        proposal: p,
        mission: m,
    })
}

pub(super) async fn enqueue(c: &mut SqliteConnection, id: &str) -> Res<()> {
    sqlx::query("INSERT INTO mission_attempts(attempt_id,mission_id,state) VALUES(?1,?2,'queued')")
        .bind(uuid())
        .bind(id)
        .execute(c)
        .await?;
    Ok(())
}

pub(super) async fn mission(c: &mut SqliteConnection, id: &str) -> Res<Mission> {
    let (proposal_id, proposal_revision, conversation_id, brief, selection): (String, u32, String, String, String) =
        sqlx::query_as(
            "SELECT proposal_id,revision,conversation_id,brief_json,selection_json FROM mission_approvals WHERE mission_id=?1",
        )
        .bind(id)
        .fetch_optional(&mut *c)
        .await?
        .ok_or(Code("mission_not_found"))?;
    let projects = sqlx::query_scalar::<_, String>(
        "SELECT project_json FROM mission_members WHERE mission_id=?1 ORDER BY ordinal",
    )
    .bind(id)
    .fetch_all(&mut *c)
    .await?
    .into_iter()
    .map(parse)
    .collect::<Res<Vec<_>>>()?;
    let (attempt_id, status, assistant_text, error): (String, String, String, Option<String>) = sqlx::query_as(
        "SELECT attempt_id,state,reply,error_code FROM mission_attempts WHERE mission_id=?1 ORDER BY sequence DESC LIMIT 1",
    )
    .bind(id)
    .fetch_one(&mut *c)
    .await?;
    let authorized: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM mission_delivery_gate WHERE mission_id=? AND build_id IS NOT NULL)",
    )
    .bind(id)
    .fetch_one(&mut *c)
    .await?;
    let phase = if !authorized {
        MissionPhase::Specify
    } else if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='lifecycle_state' AND type='table')",
    )
    .fetch_one(&mut *c)
    .await?
    {
        sqlx::query_scalar::<_, String>(
            "SELECT s.phase FROM mission_delivery_gate g JOIN lifecycle_state s USING(build_id) WHERE g.mission_id=?",
        )
        .bind(id)
        .fetch_optional(c)
        .await?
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

pub(super) async fn claim(c: &mut SqliteConnection) -> Res<Option<Mission>> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT attempt_id,mission_id FROM mission_attempts WHERE state='queued' ORDER BY sequence LIMIT 1",
    )
    .fetch_optional(&mut *c)
    .await?;
    let Some((attempt, id)) = row else {
        return Ok(None);
    };
    sqlx::query(
        "UPDATE mission_attempts SET state='running' WHERE attempt_id=?1 AND state='queued'",
    )
    .bind(attempt)
    .execute(&mut *c)
    .await?;
    mission(c, &id).await.map(Some)
}

pub(super) async fn finish(c: &mut SqliteConnection, a: &LeaderAttempt) -> Res<()> {
    let changed = sqlx::query(
        "UPDATE mission_attempts SET state=?2,reply=?3,error_code=?4 WHERE attempt_id=?1 AND state='running'",
    )
    .bind(&a.attempt_id)
    .bind(label(&a.status)?)
    .bind(&a.assistant_text)
    .bind(a.error_code.as_ref().map(label).transpose()?)
    .execute(c)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(STORE);
    }
    Ok(())
}
