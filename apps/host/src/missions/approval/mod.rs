//! Durable Mission approval and first-turn dispatch. The Host owns migrations and the process lock.
mod board;
mod checks;
mod http;
mod store;
use crate::lifecycle_contract::PermissionMode;
pub(crate) use http::router;
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_protocol::{
    AgentSelection, ApprovalResult, ApproveMissionProposal, ChangedProposalProject,
    CreateMissionProposal, Exploration, LeaderAttempt, LeaderAttemptStatus, Mission,
    MissionProposal, PlanSnapshot, PlanTurn, PlanTurnErrorCode, PlanTurnStatus, ProposalConflict,
    ProposalConflictCode, ProposalInput, ProposalProject, ProposalStatus, RetryMissionLeader,
    ReviseMissionProposal,
};
use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
};
use tokio::sync::{Notify, watch};
pub(crate) type PortFuture<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;
type Port<I, O> = Arc<dyn Fn(I) -> PortFuture<O> + Send + Sync>;
type PermissionUpdate = Pin<Box<dyn Future<Output = Res<()>> + Send>>;
type PermissionChange =
    Arc<dyn Fn(String, PermissionMode, PermissionUpdate) -> PermissionUpdate + Send + Sync>;

#[derive(Clone)]
pub(crate) struct Ports {
    pub plan_snapshot: Arc<dyn Fn() -> PortFuture<PlanSnapshot> + Send + Sync>,
    pub exploration: Port<String, Option<Exploration>>,
    pub validate_agent: Port<AgentSelection, AgentSelection>,
    pub default_agent: Arc<dyn Fn() -> PortFuture<Option<AgentSelection>> + Send + Sync>,
    pub project_location: Port<String, PathBuf>,
    pub run_leader:
        Arc<dyn Fn(Mission, watch::Receiver<bool>) -> PortFuture<LeaderAttempt> + Send + Sync>,
    pub prepare_proposal: Port<PlanTurn, Option<ProposalInput>>,
    pub change_permission: PermissionChange,
}

#[derive(Clone)]
pub(crate) struct Missions {
    path: PathBuf,
    ports: Ports,
    wake: Arc<Notify>,
}

#[derive(Debug)]
pub(crate) enum Error {
    Code(&'static str),
    Conflict(Box<ProposalConflict>),
}
use Error::Code;
type Res<T> = Result<T, Error>;
const STORE: Error = Code("store_unavailable");
const INVALID: Error = Code("invalid_request");
const LARGE: Error = Code("request_too_large");

impl From<sqlx::Error> for Error {
    fn from(_: sqlx::Error) -> Self {
        STORE
    }
}

impl Error {
    fn code(&self) -> &'static str {
        match self {
            Self::Code(code) => code,
            Self::Conflict(conflict) => match conflict.code {
                ProposalConflictCode::StaleRevision => "stale_revision",
                ProposalConflictCode::BaseChanged => "base_changed",
                ProposalConflictCode::ProposalApproved => "proposal_approved",
            },
        }
    }

    fn port(raw: String) -> Self {
        Code(match raw.as_str() {
            "unknown_project" => "unknown_project",
            "project_unavailable" => "project_unavailable",
            "exploration_unavailable" => "exploration_unavailable",
            "unknown_agent" => "unknown_agent",
            "agent_unavailable" => "agent_unavailable",
            "profile_mismatch" => "profile_mismatch",
            "unsupported_configuration" => "unsupported_configuration",
            "selection_required" => "selection_required",
            "invalid_request" => "invalid_request",
            "request_too_large" => "request_too_large",
            _ => "store_unavailable",
        })
    }
}

fn conflict(
    code: ProposalConflictCode,
    p: &MissionProposal,
    changes: Vec<ChangedProposalProject>,
) -> Error {
    Error::Conflict(Box::new(ProposalConflict {
        code,
        proposal: p.clone(),
        changed_projects: changes,
    }))
}

#[allow(
    dead_code,
    reason = "Standalone approval tests omit the managed toolkit"
)]
pub(crate) fn valid_tool_input(input: &ProposalInput) -> bool {
    checks::input(input).is_ok()
}

pub(crate) async fn open(data_dir: &Path, ports: Ports) -> Result<Missions, String> {
    let path = data_dir.join("host.sqlite3");
    let mut conn = store::connect(&path).await.map_err(|e| e.code())?;
    sqlx::query("UPDATE mission_attempts SET state='interrupted',error_code='host_interrupted' WHERE state='running'")
        .execute(&mut conn)
        .await
        .map_err(|_| "store_unavailable")?;
    Ok(Missions {
        path,
        ports,
        wake: Arc::new(Notify::new()),
    })
}

impl Missions {
    async fn read<T>(&self, f: impl AsyncFnOnce(&mut SqliteConnection) -> Res<T>) -> Res<T> {
        let mut conn = store::connect(&self.path).await?;
        let mut tx = conn.begin().await?;
        let value = f(&mut tx).await?;
        tx.commit().await?;
        Ok(value)
    }

    async fn write<T: Send + 'static>(
        &self,
        f: impl for<'a> FnOnce(
            &'a mut SqliteConnection,
        ) -> Pin<Box<dyn Future<Output = Res<T>> + Send + 'a>>
        + Send
        + 'static,
    ) -> Res<T> {
        let path = self.path.clone();
        tokio::spawn(async move {
            let mut conn = store::connect(&path).await?;
            let mut tx = conn.begin_with("BEGIN IMMEDIATE").await?;
            let value = f(&mut tx).await?;
            tx.commit().await?;
            Ok(value)
        })
        .await
        .map_err(|_| STORE)?
    }

    pub(crate) async fn lookup(&self, id: String) -> Result<Mission, String> {
        self.read(async move |c| store::mission(c, &id).await)
            .await
            .map_err(|e| e.code().to_owned())
    }

    /// Suggest a selection for display only; approval never substitutes this for the body.
    pub(crate) async fn suggested_leader(&self) -> Result<Option<AgentSelection>, String> {
        (self.ports.default_agent)()
            .await
            .map_err(|e| Error::port(e).code().to_owned())
    }

    async fn origin(&self, id: &str) -> Res<PlanTurn> {
        let turn = (self.ports.plan_snapshot)()
            .await
            .map_err(Error::port)?
            .turns
            .into_iter()
            .find(|t| t.request_id == id)
            .ok_or(Code("origin_turn_not_found"))?;
        if turn.status != PlanTurnStatus::Completed {
            return Err(Code("origin_turn_not_completed"));
        }
        Ok(turn)
    }

    async fn evidence(&self, ids: &[String]) -> Res<Vec<Exploration>> {
        let mut records = Vec::with_capacity(ids.len());
        for id in ids {
            let record = (self.ports.exploration)(id.clone())
                .await
                .map_err(Error::port)?
                .filter(|e| e.exploration_id == *id && e.status == PlanTurnStatus::Completed)
                .ok_or(Code("exploration_unavailable"))?;
            records.push(record);
        }
        Ok(records)
    }

    async fn selection(&self, value: &AgentSelection) -> Res<()> {
        checks::selection(value)?;
        let verified = (self.ports.validate_agent)(value.clone())
            .await
            .map_err(Error::port)?;
        if verified != *value {
            return Err(Code("unsupported_configuration"));
        }
        Ok(())
    }

    async fn draft(
        &self,
        origin: &str,
        input: ProposalInput,
    ) -> Res<(MissionProposal, Vec<Exploration>)> {
        checks::input(&input)?;
        self.origin(origin).await?;
        let evidence = self.evidence(&input.brief.exploration_ids).await?;
        if let Some(s) = &input.leader_selection {
            self.selection(s).await?;
        }
        let mut projects = Vec::with_capacity(input.projects.len());
        for p in input.projects {
            let path = (self.ports.project_location)(p.project_id.clone())
                .await
                .map_err(Error::port)?;
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_str()
                .ok_or(Code("project_unavailable"))?
                .to_owned();
            let base_commit = checks::tip(&path, &p.base_branch)
                .await?
                .ok_or(Code("base_unavailable"))?;
            projects.push(ProposalProject {
                project_id: p.project_id,
                name,
                base_branch: p.base_branch,
                base_commit,
            });
        }
        projects.sort_by(|a, b| a.project_id.cmp(&b.project_id));
        Ok((
            MissionProposal {
                proposal_id: store::uuid(),
                origin_request_id: origin.to_owned(),
                revision: 1,
                status: ProposalStatus::Draft,
                brief: input.brief,
                projects,
                leader_selection: input.leader_selection,
                mission_id: None,
            },
            evidence,
        ))
    }

    async fn create(&self, req: CreateMissionProposal) -> Res<(bool, MissionProposal)> {
        checks::id(&req.request_id)?;
        checks::id(&req.origin_request_id)?;
        let op = store::Operation::new(&req.request_id, "create", &req.origin_request_id, &req)?;
        let known = op.clone();
        if let Some(p) = self.read(async move |c| known.proposal(c).await).await? {
            return Ok((false, p));
        }
        let (draft, evidence) = self.draft(&req.origin_request_id, req.input).await?;
        self.write(move |c| {
            Box::pin(async move {
                if let Some(p) = op.proposal(c).await? {
                    return Ok((false, p));
                }
                let existing = store::by_origin(c, &draft.origin_request_id).await?;
                let created = existing.is_none();
                let p = match existing {
                    Some(p) => p,
                    None => {
                        store::insert_proposal(c, &draft, &evidence).await?;
                        draft
                    }
                };
                op.record(c, &p.proposal_id).await?;
                Ok((created, p))
            })
        })
        .await
    }

    pub(crate) async fn prepare_from_turn(
        &self,
        turn: PlanTurn,
    ) -> Result<Option<MissionProposal>, String> {
        self.prepare(turn).await.map_err(|e| e.code().to_owned())
    }

    async fn prepare(&self, turn: PlanTurn) -> Res<Option<MissionProposal>> {
        if turn.status != PlanTurnStatus::Completed {
            return Ok(None);
        }
        checks::id(&turn.request_id)?;
        let origin = turn.request_id.clone();
        if let Some(p) = self
            .read(async move |c| store::by_origin(c, &origin).await)
            .await?
        {
            return Ok(Some(p));
        }
        let source = self.origin(&turn.request_id).await?;
        let Some(input) = (self.ports.prepare_proposal)(source)
            .await
            .map_err(Error::port)?
        else {
            return Ok(None);
        };
        self.create(CreateMissionProposal {
            request_id: store::uuid(),
            origin_request_id: turn.request_id,
            input,
        })
        .await
        .map(|(_, p)| Some(p))
    }

    async fn revise(&self, id: String, req: ReviseMissionProposal) -> Res<MissionProposal> {
        checks::id(&id)?;
        checks::id(&req.request_id)?;
        let op = store::Operation::new(&req.request_id, "revise", &id, &req)?;
        let first = op.clone();
        let key = id.clone();
        let (replay, current) = self
            .read(async move |c| {
                if let Some(p) = first.proposal(c).await? {
                    return Ok((true, p));
                }
                let p = store::proposal(c, &key).await?;
                store::editable(&p, req.expected_revision)?;
                Ok((false, p))
            })
            .await?;
        if replay {
            return Ok(current);
        }
        let (mut replacement, evidence) = self.draft(&current.origin_request_id, req.input).await?;
        self.write(move |c| {
            Box::pin(async move {
                if let Some(p) = op.proposal(c).await? {
                    return Ok(p);
                }
                let p = store::proposal(c, &id).await?;
                store::editable(&p, req.expected_revision)?;
                replacement.proposal_id = id;
                replacement.revision = p
                    .revision
                    .checked_add(1)
                    .ok_or(Code("revision_exhausted"))?;
                store::revise(c, &replacement, &evidence).await?;
                op.record(c, &replacement.proposal_id).await?;
                Ok(replacement)
            })
        })
        .await
    }

    async fn approve(
        &self,
        id: String,
        req: ApproveMissionProposal,
        permission_mode: Option<PermissionMode>,
    ) -> Res<(bool, ApprovalResult)> {
        checks::id(&id)?;
        let key = id.clone();
        let reviewed = req.clone();
        let (proposal, replay) = self
            .read(async move |c| store::approval_state(c, &key, &reviewed, permission_mode).await)
            .await?;
        if let Some(mission) = replay {
            return Ok((false, ApprovalResult { proposal, mission }));
        }
        let preflight = self.preflight(&proposal, &req).await;
        let result = self
            .write(move |c| {
                Box::pin(async move {
                    // A concurrent successful approval wins, even if our Git/profile check failed.
                    let (p, replay) = store::approval_state(c, &id, &req, permission_mode).await?;
                    if let Some(mission) = replay {
                        return Ok((
                            false,
                            ApprovalResult {
                                proposal: p,
                                mission,
                            },
                        ));
                    }
                    let changes = preflight?;
                    if !changes.is_empty() {
                        return Err(conflict(ProposalConflictCode::BaseChanged, &p, changes));
                    }
                    Ok((
                        true,
                        store::approve(c, p, req.leader_selection, permission_mode).await?,
                    ))
                })
            })
            .await?;
        if result.0 {
            self.wake.notify_one();
        }
        Ok(result)
    }

    async fn preflight(
        &self,
        p: &MissionProposal,
        req: &ApproveMissionProposal,
    ) -> Res<Vec<ChangedProposalProject>> {
        self.origin(&p.origin_request_id).await?;
        self.evidence(&p.brief.exploration_ids).await?;
        // A null override allows an explicit choice. A mutable default is a display suggestion,
        // never an authority to replace (or reject) the exact selection the user approved.
        if p.leader_selection
            .as_ref()
            .is_some_and(|s| s != &req.leader_selection)
        {
            return Err(Code("request_id_conflict"));
        }
        self.selection(&req.leader_selection).await?;
        let mut changes = Vec::new();
        for project in &p.projects {
            let path = (self.ports.project_location)(project.project_id.clone())
                .await
                .map_err(Error::port)?;
            let actual = checks::tip(&path, &project.base_branch).await?;
            if actual.as_ref() != Some(&project.base_commit) {
                changes.push(ChangedProposalProject {
                    project_id: project.project_id.clone(),
                    expected_commit: project.base_commit.clone(),
                    current_commit: actual,
                });
            }
        }
        Ok(changes)
    }

    async fn retry(&self, id: String, req: RetryMissionLeader) -> Res<(bool, Mission)> {
        checks::id(&id)?;
        checks::id(&req.request_id)?;
        checks::id(&req.expected_attempt_id)?;
        let op = store::Operation::new(&req.request_id, "retry", &id, &req)?;
        let result = self
            .write(move |c| {
                Box::pin(async move {
                    if let Some(key) = op.replay(c).await? {
                        return Ok((false, store::mission(c, &key).await?));
                    }
                    let m = store::mission(c, &id).await?;
                    // The same IMMEDIATE transaction as enqueue closes both
                    // races: Specify's reciprocal idle check and Build authorization.
                    if m.phase != sakti_protocol::MissionPhase::Specify
                        || sqlx::query_scalar::<_, bool>(
                            "SELECT EXISTS(SELECT 1 FROM specify_turns
                         WHERE mission_id=? AND state IN ('queued','running'))",
                        )
                        .bind(&id)
                        .fetch_one(&mut *c)
                        .await?
                        || m.leader_attempt.attempt_id != req.expected_attempt_id
                        || !matches!(
                            m.leader_attempt.status,
                            LeaderAttemptStatus::Failed | LeaderAttemptStatus::Interrupted
                        )
                    {
                        return Err(Code("leader_attempt_conflict"));
                    }
                    store::enqueue(c, &id).await?;
                    op.record(c, &id).await?;
                    Ok((true, store::mission(c, &id).await?))
                })
            })
            .await?;
        if result.0 {
            self.wake.notify_one();
        }
        Ok(result)
    }

    pub(crate) async fn run_pending(&self, mut stop: watch::Receiver<bool>) -> Result<(), String> {
        while !*stop.borrow() && stop.has_changed().is_ok() {
            let Some(mission) = self
                .write(|c| Box::pin(store::claim(c)))
                .await
                .map_err(|e| e.code())?
            else {
                tokio::select! {
                    _ = self.wake.notified() => {}, r = stop.changed() => {
                        if r.is_err() {
                            break;
                        }
                    }
                }
                continue;
            };
            let id = mission.leader_attempt.attempt_id.clone();
            // The integration adapter owns cancellation and reaping. Await it even during shutdown.
            let result = (self.ports.run_leader)(mission, stop.clone()).await;
            let mut terminal = match result {
                Ok(a) if a.attempt_id == id && checks::terminal(&a) => a,
                other => {
                    let code = match other.as_ref().err().map(String::as_str) {
                        Some(
                            "agent_unavailable"
                            | "harness_unavailable"
                            | "unsupported_configuration"
                            | "unknown_agent",
                        ) => PlanTurnErrorCode::HarnessUnavailable,
                        Some("harness_auth_required") => PlanTurnErrorCode::HarnessAuthRequired,
                        Some("harness_timeout") => PlanTurnErrorCode::HarnessTimeout,
                        Some("host_interrupted") => PlanTurnErrorCode::HostInterrupted,
                        Some("reply_too_large") => PlanTurnErrorCode::ReplyTooLarge,
                        _ => PlanTurnErrorCode::HarnessFailed,
                    };
                    LeaderAttempt {
                        attempt_id: id,
                        status: if code == PlanTurnErrorCode::HostInterrupted {
                            LeaderAttemptStatus::Interrupted
                        } else {
                            LeaderAttemptStatus::Failed
                        },
                        assistant_text: String::new(),
                        error_code: Some(code),
                    }
                }
            };
            // Keep the Plan adapter's 32 KiB visible-reply bound even for a broken port.
            if terminal.assistant_text.len() > 32 * 1024 {
                let end = terminal.assistant_text.floor_char_boundary(32 * 1024);
                terminal.assistant_text.truncate(end);
                terminal.status = LeaderAttemptStatus::Failed;
                terminal.error_code = Some(PlanTurnErrorCode::ReplyTooLarge);
            }
            self.write(move |c| Box::pin(async move { store::finish(c, &terminal).await }))
                .await
                .map_err(|e| e.code())?;
        }
        Ok(())
    }
}
