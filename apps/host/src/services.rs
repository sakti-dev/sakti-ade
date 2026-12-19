//! Host composition: migrations, service wiring and startup/shutdown barriers.

#[path = "missions/specify/bindings.rs"]
pub(crate) mod leader_bindings;
#[path = "missions/specify/rework_port.rs"]
pub(crate) mod leader_rework;
#[path = "toolkits/leader.rs"]
mod toolkit_leader;
#[path = "workers/execution/production.rs"]
mod worker_production;

pub(crate) use worker_production::configured_models as pi_worker_models;

use sakti_runtime_contract::prompts;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, Weak},
};

use rusqlite::params;
use sakti_protocol::{
    AgentAvailability, AgentConfiguration, AgentSelection, LeaderAttempt, LeaderAttemptStatus,
    Mission, PlanTurn, PlanTurnErrorCode, PlanTurnStatus, ProposalInput,
};
use sakti_runtime_contract::{DispatchState, RunErrorCode, RunFailure, RunPurpose};
use tokio::{sync::watch, task::JoinHandle};

use crate::{
    agents, db,
    harnesses::{Harnesses, toolkits},
    missions::{
        approval::{self, Missions, Ports},
        build as builds, integration as worker_integration,
        lifecycle::Lifecycle,
        merge as mission_merge, specify, verify as mission_verify, work_slices,
    },
    plan::Plan,
    projects, worker_execution,
    workers::recovery as worker_recovery,
};

pub(crate) struct Services {
    pub(crate) agents: agents::Agents,
    pub(crate) missions: Missions,
    pub(crate) specify: specify::Specify,
    pub(crate) builds: Arc<builds::Builds>,
    pub(crate) slices: work_slices::WorkSlices,
    pub(crate) lifecycle: Lifecycle,
    pub(crate) workers: worker_execution::Service,
    pub(crate) worker_capabilities: axum::Router,
    pub(crate) integration: worker_integration::Service,
    pub(crate) verify: mission_verify::Service,
    pub(crate) merge: mission_merge::Service,
    preparation: JoinHandle<()>,
    dispatchers: [JoinHandle<Result<(), String>>; 10],
}

impl Services {
    pub(crate) async fn start(
        root: PathBuf,
        plan: Plan,
        runtime: Harnesses,
        stop: watch::Receiver<bool>,
        ws_hub: crate::ws::WsHub,
    ) -> Result<Self, String> {
        let data = root.clone();
        let agents = tokio::task::spawn_blocking(move || {
            db::migrate_services(&data)?;
            agents::open(&data)
        })
        .await
        .map_err(|_| "Service startup failed")??;
        let plan_runtime = runtime.clone();
        plan.harness
            .plan_tools
            .set(Arc::new(move |turn, projects, selection, native| {
                crate::plan::codemode::captain_port(
                    &plan_runtime,
                    turn,
                    projects,
                    selection,
                    native,
                    |input| {
                        approval::valid_tool_input(input)
                            && input
                                .projects
                                .iter()
                                .all(|p| builds::git::branch(&p.base_branch))
                    },
                    crate::plan::toolkit_explore,
                )
            }))
            .map_err(|_| "Plan tools already set")?;
        let entry: Entry = Arc::default();
        let ports = ports(
            root.clone(),
            plan.clone(),
            agents.clone(),
            runtime.clone(),
            entry.clone(),
        );
        let data = root.clone();
        let missions = tokio::task::spawn_blocking(move || approval::open(&data, ports))
            .await
            .map_err(|_| "Mission startup failed")??;
        let suggested = missions.suggested_leader().await?;
        tracing::debug!(
            event = "leader_default_loaded",
            configured = suggested.is_some()
        );
        let data = root.clone();
        let build_missions = missions.clone();
        let ports = specify_ports(missions.clone(), agents.clone(), plan.harness.run.clone());
        let specify_runtime = runtime.clone();
        let adjustment_runtime = runtime.clone();
        let rework_map = leader_rework::ReworkMap::default();
        let grant_map = rework_map.clone();
        let unified_runtime = runtime.clone();
        let unified_agents = agents.clone();
        let (specify, builds) = tokio::task::spawn_blocking(move || {
            // The hint reads only the durable Build ledger. A weak reference
            // breaks ownership, and approved_revision never calls the hint.
            let (ports, ledger) = ports;
            let specify = specify::open(&data, ports)?;
            specify.install_tools(Arc::new(
                move |mission, request, revision, pending, validate| {
                    toolkits::leader(
                        &specify_runtime,
                        mission,
                        request,
                        revision,
                        crate::plan::toolkit_explore,
                        pending,
                        validate,
                        specify::valid_tool_draft,
                    )
                },
            ))?;
            let builds = Arc::new(builds::open(
                &data,
                build_ports(data.clone(), specify.clone(), build_missions),
            )?);
            if toolkits::codemode::port::roles_enabled() {
                let weak = Arc::downgrade(&builds);
                specify.install_unified(
                    Arc::new(move |turn| {
                        let weak = weak.clone();
                        let host = unified_runtime.clone();
                        let agents = unified_agents.clone();
                        let rework = grant_map.clone();
                        Box::pin(async move {
                            leader_bindings::bind(
                                host,
                                weak.upgrade().ok_or("host_stopped")?,
                                agents,
                                turn,
                                rework,
                            )
                            .await
                        })
                    }),
                    builds::leader_graph::settle,
                )?;
                builds
                    .graph_reservation
                    .set(builds::leader_graph::reserve)
                    .map_err(|_| "Graph reservation already installed")?;
            }
            entry
                .set((Arc::downgrade(&builds), specify.downgrade()))
                .map_err(|_| "Leader already installed")?;
            let wake = builds.preparation_wake();
            specify.install_adjustments(Arc::new(move |db, mission, turn| {
                if let Some(access) = builds::recovery::Access::capture(db, mission, turn)? {
                    return Ok(Some(toolkits::build_recovery_port(
                        &adjustment_runtime,
                        turn,
                        access,
                        wake.clone(),
                    )));
                }
                let access = crate::work_slices::adjustment::capture(db, mission, turn)?;
                Ok(access.map(|a| toolkits::adjustment_port(&adjustment_runtime, turn, a)))
            }))?;
            ledger
                .set(Arc::downgrade(&builds))
                .map_err(|_| "Build ledger already set")?;
            Ok::<_, String>((specify, builds))
        })
        .await
        .map_err(|_| "Delivery startup failed")??;
        let data = root.clone();
        let run = plan.harness.run.clone();
        let recovery_runtime = runtime.clone();
        let recovery_root = root.clone();
        let repair = merge_repair(plan.clone(), runtime.clone());
        let slots = Arc::new(worker_execution::SlotController::default());
        let backends = worker_production::backends(&runtime, slots.clone(), ws_hub);
        let worker_capabilities = worker_production::dispatch::router(
            runtime.clone(),
            backends
                .iter()
                .map(|backend| backend.capability.clone())
                .collect(),
        );
        let leader_runtime = runtime.clone();
        let leader_root = root.clone();
        let verify_runtime = runtime.clone();
        let repair_spec = specify.clone();
        let repair_missions = missions.clone();
        // Retain the unscoped fallback. Never share a rework grant or session.
        let independent_review = runtime.run_port();
        let slice_runtime = runtime.clone();
        let snapshot_runtime = runtime.clone();
        let snapshot: mission_verify::VerdictGrant = Arc::new(
            move |attempt, selection, read: mission_verify::SnapshotRead, receipt| {
                toolkits::verify_submission(&snapshot_runtime, attempt, selection, read, receipt)
            },
        );
        let integration_builds = builds.clone();
        let notice_specify = specify.clone();
        let notice_missions = missions.clone();
        let codemode_runtime = runtime.clone();
        let (workers, integration, verify, merge) = tokio::task::spawn_blocking(move || {
            let (legacy, native) = worker_production::dispatch::ports(
                runtime,
                backends,
                worker_production::native_registrations(),
            )?;
            let workers = worker_execution::open_with_slots(data.clone(), legacy, slots)?.with_native_gate(native);
            let integration = worker_integration::open(
                data.clone(),
                {
                    let legacy=worker_integration::production(data.clone(), run.clone());
                    Arc::new(move|notice,stop|{
                        if !toolkits::codemode::port::roles_enabled() || crate::harnesses::roles::codemode_ready(&notice.selection.configuration.agent_id).is_err(){return legacy(notice,stop)}
                        let specify=notice_specify.clone();let missions=notice_missions.clone();
                        Box::pin(async move{
                            let failure=|_|RunFailure{code:RunErrorCode::Unavailable,dispatch:DispatchState::NotDispatched};
                            let m=missions.lookup(notice.build.mission_id.clone()).await.map_err(failure)?;
                            let prompt=format!("Acknowledge this fixed integration event, not a new instruction: {}",serde_json::json!({"project_id":notice.project_id,"kind":notice.kind,"source_id":notice.source_id,"build":notice.build}));
                            let t=specify.run_unified_leader_turn(m,"incident",notice.event_id,notice.selection,prompt,stop).await.map_err(failure)?;
                            if t.status!=sakti_protocol::MissionTurnStatus::Completed{return Err(RunFailure{code:RunErrorCode::ProviderFailed,dispatch:DispatchState::Dispatched})}
                            Ok(())
                        })
                    })
                },
            )?;
            let integration = integration.with_mission_lock(move |mission| {
                integration_builds.merge_lock(mission)
            });
            let verify = mission_verify::open(
                data.clone(),
                mission_verify::Ports::scoped(
                    data.clone(),
                    independent_review,
                    Some(Arc::new(move |request, validate| {
                        if toolkits::codemode::port::roles_enabled() && crate::harnesses::roles::codemode_ready(&request.leader.configuration.agent_id).is_ok(){
                            return leader_rework::bind(rework_map.clone(),repair_spec.clone(),repair_missions.clone(),request,validate);
                        }
                        toolkits::rework(
                            &verify_runtime,
                            &request.run_id,
                            request.leader.clone(),
                            request.input.clone(),
                            request.findings.clone(),
                            &request.accepted,
                            validate,
                        )
                    })),
                )
                .with_verdict_tools(snapshot)
                .with_codemode(codemode_runtime),
            )?;
            let merge = mission_merge::open(data, repair)?;
            Ok::<_, String>((workers, integration, verify, merge))
        })
        .await
        .map_err(|_| "Lifecycle startup failed")??;
        let lifecycle = Lifecycle::new(
            root.clone(),
            workers.clone(),
            integration.clone(),
            verify.clone(),
            builds.audited.subscribe(),
        );
        // Recovery completes before any durable queue starts dispatching.
        let leader = missions.clone();
        let followup = specify.clone();
        let worktrees = builds.clone();
        let (s1, s2, s3) = (stop.clone(), stop.clone(), stop.clone());
        let slices =
            work_slices::WorkSlices::new(&builds, plan.clone(), agents.clone(), slice_runtime);
        let pump = slices.clone();
        let conversations = specify.clone();
        let leader_missions = missions.clone();
        let dispatchers = [
            tokio::spawn(async move { leader.run_pending(s1).await }),
            tokio::spawn(async move { followup.run_pending(s2).await }),
            tokio::spawn(async move { worktrees.run_pending(s3).await }),
            after_audit(&builds, &stop, move |stop| async move {
                pump.run_pending(stop).await
            }),
            {
                let workers = workers.clone();
                after_audit(&builds, &stop, move |stop| async move {
                    workers.run_pending(stop).await
                })
            },
            {
                let integration = integration.clone();
                after_audit(&builds, &stop, move |stop| async move {
                    integration.run_pending(stop).await
                })
            },
            {
                let verify = verify.clone();
                after_audit(&builds, &stop, move |stop| async move {
                    verify.run_pending(stop).await
                })
            },
            {
                let merge = merge.clone();
                after_audit(&builds, &stop, move |stop| async move {
                    merge.run_pending(stop).await
                })
            },
            after_audit(&builds, &stop, move |stop| async move {
                worker_recovery::run_pending(
                    recovery_root,
                    move |req, result| worker_recovery::tools(&recovery_runtime, req, result),
                    stop,
                )
                .await
            }),
            after_audit(&builds, &stop, move |stop| async move {
                toolkit_leader::run_pending(
                    leader_root,
                    leader_runtime,
                    leader_missions,
                    conversations,
                    stop,
                )
                .await
            }),
        ];
        let preparation = tokio::spawn(prepare_completed(root, plan, missions.clone(), stop));
        Ok(Self {
            agents,
            missions,
            specify,
            builds,
            slices,
            lifecycle,
            workers,
            worker_capabilities,
            integration,
            verify,
            merge,
            preparation,
            dispatchers,
        })
    }

    pub(crate) async fn shutdown(self) -> Result<(), String> {
        // Do not detach a sibling if any one job fails.
        let mut result = self
            .preparation
            .await
            .map_err(|_| "Proposal worker failed".to_owned());
        for worker in self.dispatchers {
            let finished = worker.await.map_err(|_| "Service worker failed".to_owned());
            result = result.and(finished.and_then(|r| r));
        }
        result
    }
}

fn after_audit<F>(
    builds: &builds::Builds,
    stop: &watch::Receiver<bool>,
    run: impl FnOnce(watch::Receiver<bool>) -> F + Send + 'static,
) -> JoinHandle<Result<(), String>>
where
    F: std::future::Future<Output = Result<(), String>> + Send + 'static,
{
    let mut audited = builds.audited.subscribe();
    let stop = stop.clone();
    tokio::spawn(async move {
        tokio::select! {
            () = builds::git::stopped(stop.clone()) => return Ok(()),
            result = async { audited.wait_for(|ready| *ready).await.map(|_| ()) } => {
                result.map_err(|_| "Build audit stopped")?;
            },
        }
        run(stop).await
    })
}

fn merge_repair(plan: Plan, runtime: Harnesses) -> mission_merge::RepairPort {
    Arc::new(move |request, stop| {
        let plan = plan.clone();
        let runtime = runtime.clone();
        Box::pin(async move {
            let instructions = format!(
                "{}\n\nEvidence: {}",
                prompts::with_common(prompts::MERGE_ASSESSMENT),
                serde_json::json!({
                    "review": request.input,
                    "project_id": request.project_id,
                    "conflict": request.evidence,
                }),
            );
            let candidate = toolkits::Submitted::default();
            let submission = toolkits::Submission {
                name: "submit_merge_candidate",
                description: "Submit an existing equivalent commit identified in the conflict evidence.",
                schema: serde_json::json!({"type":"object", "additionalProperties":false,
                    "required":["candidate_commit"],"properties":{"candidate_commit":{"type":"string"}}}),
                validate: Arc::new(|args| {
                    args.as_object().is_some_and(|value| value.len() == 1)
                        && args["candidate_commit"]
                            .as_str()
                            .is_some_and(builds::git::oid)
                }),
                result: candidate.clone(),
                human_approval: false,
            };
            let (_, outcome) = plan
                .harness
                .isolated_with(
                    request.leader.clone(),
                    RunPurpose::Proposal,
                    request.operation_id.clone(),
                    instructions,
                    "Assess the recorded merge conflict.",
                    stop,
                    |req, _| toolkits::submission(&runtime, req, submission),
                )
                .await;
            outcome.map_err(|error| RunFailure {
                code: match error {
                    PlanTurnErrorCode::HostInterrupted => RunErrorCode::Cancelled,
                    PlanTurnErrorCode::HarnessTimeout => RunErrorCode::Timeout,
                    _ => RunErrorCode::Protocol,
                },
                dispatch: DispatchState::Dispatched,
            })?;
            if let Some(candidate_commit) = candidate
                .get()
                .and_then(|args| args["candidate_commit"].as_str())
                && let Ok(evidence_id) = request.evidence_id(candidate_commit)
            {
                return Ok(mission_merge::RepairOutcome::Equivalent {
                    candidate_commit: candidate_commit.to_owned(),
                    evidence_id,
                });
            }
            Ok(mission_merge::RepairOutcome::RequiresReview {
                reason: "combined_verify_required".into(),
            })
        })
    })
}

type Ledger = Arc<OnceLock<Weak<builds::Builds>>>;

fn specify_ports(
    missions: Missions,
    agents: agents::Agents,
    run: sakti_runtime_contract::RunPort,
) -> (specify::Ports, Ledger) {
    let ledger = Ledger::default();
    let hint = ledger.clone();
    let ports = specify::Ports {
        mission: Arc::new(move |id| {
            let service = missions.clone();
            Box::pin(async move { service.lookup(id).await })
        }),
        validate_agent: Arc::new(move |selection| {
            let service = agents.clone();
            Box::pin(async move { service.validate(selection, true).await })
        }),
        run,
        graph: |db, mission, build| {
            use crate::missions::work_slices::store::{Lookup, lookup};
            let Lookup::Found(graph) = lookup(db, mission)? else {
                return Err(rusqlite::Error::InvalidQuery);
            };
            if graph.build_id != build {
                return Err(rusqlite::Error::InvalidQuery);
            }
            // Include recent repairs first. Never export attempt paths or private settings.
            let mut slices = Vec::new();
            for item in graph.slices.iter().rev().filter(|s| !s.retired).take(64) {
                let slice = item.slice();
                slices.push(serde_json::json!({
                    "id": slice.id, "project_id": slice.project_id, "title": slice.title,
                    "depends_on": slice.depends_on, "preparation": item.state,
                }));
            }
            Ok(serde_json::json!({
                "graph_state": graph.graph_state, "recent_active_slices": slices,
                "active_count": graph.slices.iter().filter(|s| !s.retired).count(),
            }))
        },
        build_preparation: Arc::new(move |id| {
            let service = hint.get().and_then(Weak::upgrade);
            Box::pin(async move { service.ok_or("store_unavailable")?.current(id).await })
        }),
    };
    (ports, ledger)
}

fn build_ports(root: PathBuf, specify: specify::Specify, missions: Missions) -> builds::Ports {
    builds::Ports {
        mission: Arc::new(move |id| {
            let service = missions.clone();
            Box::pin(async move { service.lookup(id).await })
        }),
        approved_spec: Arc::new(move |id, revision| {
            let service = specify.clone();
            Box::pin(async move { service.approved_revision(id, revision).await })
        }),
        project_location: Arc::new(move |id| Box::pin(project_location(root.clone(), id))),
    }
}

type Entry = Arc<OnceLock<(Weak<builds::Builds>, specify::WeakSpecify)>>;
fn ports(
    root: PathBuf,
    plan: Plan,
    agents: agents::Agents,
    runtime: Harnesses,
    entry: Entry,
) -> Ports {
    let snapshot = plan.clone();
    let evidence = plan.clone();
    let validate = agents.clone();
    let defaults = agents.clone();
    let location = root.clone();
    let leader_agents = agents.clone();
    let leader_plan = plan.clone();
    Ports {
        plan_snapshot: Arc::new(move || {
            let p = snapshot.clone();
            Box::pin(async move { p.snapshot().await.map_err(|_| "store_unavailable".into()) })
        }),
        exploration: Arc::new(move |id| {
            let p = evidence.clone();
            Box::pin(async move {
                p.exploration(id)
                    .await
                    .map_err(|_| "store_unavailable".into())
            })
        }),
        validate_agent: Arc::new(move |s| {
            let a = validate.clone();
            Box::pin(async move { a.validate(s, false).await })
        }),
        default_agent: Arc::new(move || {
            let a = defaults.clone();
            let h = runtime.clone();
            Box::pin(async move { default_selection(&a, &h).await })
        }),
        project_location: Arc::new(move |id| {
            let r = location.clone();
            Box::pin(project_location(r, id))
        }),
        run_leader: Arc::new(move |mission, stop| {
            let a = leader_agents.clone();
            let p = leader_plan.clone();
            let entry = entry.clone();
            Box::pin(async move {
                if !toolkits::codemode::port::roles_enabled()
                    || crate::harnesses::roles::codemode_ready(
                        &mission.leader_selection.configuration.agent_id,
                    )
                    .is_err()
                {
                    return run_leader(p, a, mission, stop).await;
                }
                let (builds, specify) = entry.get().ok_or("host_stopped")?;
                let builds = builds.upgrade().ok_or("host_stopped")?;
                builds
                    .ensure_mission_worktrees(&mission, &stop)
                    .await
                    .map_err(|_| "project_unavailable")?;
                a.validate(mission.leader_selection.clone(), true).await?;
                let selection = mission.leader_selection.clone();
                let id = mission.leader_attempt.attempt_id.clone();
                let prompt = mission.brief.objective.clone();
                let t = specify
                    .upgrade()
                    .ok_or("host_stopped")?
                    .run_unified_leader_turn(
                        mission,
                        "kickoff",
                        id.clone(),
                        selection,
                        prompt,
                        stop,
                    )
                    .await?;
                use sakti_protocol::MissionTurnStatus as S;
                let (status, error_code) = match t.status {
                    S::Completed => (LeaderAttemptStatus::Completed, None),
                    S::Interrupted | S::Cancelled => (
                        LeaderAttemptStatus::Interrupted,
                        Some(PlanTurnErrorCode::HostInterrupted),
                    ),
                    _ => (
                        LeaderAttemptStatus::Failed,
                        Some(PlanTurnErrorCode::HarnessFailed),
                    ),
                };
                Ok(LeaderAttempt {
                    attempt_id: id,
                    status,
                    assistant_text: t.assistant_text,
                    error_code,
                })
            })
        }),
        prepare_proposal: Arc::new(move |turn| {
            let r = root.clone();
            Box::pin(prepare_proposal(r, turn))
        }),
    }
}

async fn default_selection(
    agents: &agents::Agents,
    runtime: &Harnesses,
) -> Result<Option<AgentSelection>, String> {
    if let Some(selection) = agents.preferences().await?.default_selection {
        return Ok(Some(selection));
    }
    let mut supported = runtime
        .catalog()
        .await?
        .agents
        .into_iter()
        .filter(|a| a.availability == AgentAvailability::Available);
    let first = supported.next();
    Ok(match (first, supported.next()) {
        (Some(agent), None) => Some(AgentSelection {
            configuration: AgentConfiguration {
                agent_id: agent.agent_id,
                model: None,
                options: BTreeMap::new(),
            },
            profile_id: None,
        }),
        _ => None,
    })
}

async fn project_location(root: PathBuf, id: String) -> Result<PathBuf, String> {
    tokio::task::spawn_blocking(move || {
        let db = db::open(root.join("host.sqlite3"), db::Policy::ProjectLookup)
            .map_err(|_| "store_unavailable")?;
        let row = db
            .query_row(
                "SELECT root_path,common_dir FROM projects WHERE project_id=?1",
                [&id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .map_err(|e| {
                if matches!(e, rusqlite::Error::QueryReturnedNoRows) {
                    "unknown_project"
                } else {
                    "store_unavailable"
                }
            })?;
        let checkout =
            projects::git::checkout(Path::new(&row.0)).map_err(|_| "project_unavailable")?;
        if checkout.root != Path::new(&row.0) || checkout.common_dir != Path::new(&row.1) {
            return Err("project_unavailable".into());
        }
        Ok(checkout.root)
    })
    .await
    .map_err(|_| "store_unavailable".to_owned())?
}

async fn run_leader(
    plan: Plan,
    agents: agents::Agents,
    mission: Mission,
    stop: watch::Receiver<bool>,
) -> Result<LeaderAttempt, String> {
    agents
        .validate(mission.leader_selection.clone(), true)
        .await?;
    let skills = match crate::projects::workflow_skills::load(
        &plan.harness.root,
        mission
            .projects
            .iter()
            .map(|p| p.project_id.clone())
            .collect(),
        crate::projects::workflow_skills::Role::Specify,
    )
    .await
    {
        Ok(skills) => skills,
        Err(message) => {
            return Ok(LeaderAttempt {
                attempt_id: mission.leader_attempt.attempt_id,
                status: LeaderAttemptStatus::Failed,
                assistant_text: message,
                error_code: Some(PlanTurnErrorCode::HarnessFailed),
            });
        }
    };
    let mut evidence = Vec::new();
    for id in &mission.brief.exploration_ids {
        let record = plan
            .exploration(id.clone())
            .await
            .map_err(|_| "store_unavailable")?
            .ok_or("exploration_unavailable")?;
        evidence.push(record);
    }
    let prompt = format!(
        "{}\n\nMission: {}\nEvidence: {}{skills}",
        prompts::with_common(prompts::SPECIFY),
        serde_json::to_string(&mission).map_err(|_| "harness_failed")?,
        serde_json::to_string(&evidence).map_err(|_| "harness_failed")?
    );
    let (text, result) = plan
        .harness
        .isolated_turn(
            mission.leader_selection.clone(),
            RunPurpose::Specify,
            mission.leader_attempt.attempt_id.clone(),
            prompt,
            prompts::SPECIFY_KICKOFF,
            stop,
        )
        .await;
    let error_code = result.err();
    let status = match error_code {
        None => LeaderAttemptStatus::Completed,
        Some(PlanTurnErrorCode::HostInterrupted) => LeaderAttemptStatus::Interrupted,
        _ => LeaderAttemptStatus::Failed,
    };
    Ok(LeaderAttempt {
        attempt_id: mission.leader_attempt.attempt_id,
        status,
        assistant_text: text,
        error_code,
    })
}

async fn prepare_proposal(root: PathBuf, turn: PlanTurn) -> Result<Option<ProposalInput>, String> {
    toolkits::proposal(&root, &turn.request_id).await
}

async fn prepare_completed(
    root: PathBuf,
    plan: Plan,
    missions: Missions,
    mut stop: watch::Receiver<bool>,
) {
    while !*stop.borrow() {
        match plan.snapshot().await {
            Ok(snapshot) => {
                for turn in snapshot
                    .turns
                    .into_iter()
                    .filter(|t| t.status == PlanTurnStatus::Completed)
                {
                    if *stop.borrow() {
                        break;
                    }
                    let data = root.clone();
                    let id = turn.request_id.clone();
                    let claimed = tokio::task::spawn_blocking(move || -> rusqlite::Result<bool> {
                        let db = db::open(data.join("host.sqlite3"), db::Policy::Preparation)?;
                        Ok(db.execute(
                            "INSERT OR IGNORE INTO mission_preparations(request_id,state) VALUES (?1,'running')",
                            [id],
                        )? == 1)
                    })
                    .await;
                    if !matches!(claimed, Ok(Ok(true))) {
                        continue;
                    }
                    let id = turn.request_id.clone();
                    let result = missions.prepare_from_turn(turn).await;
                    if let Err(code) = &result {
                        tracing::warn!(event="proposal_preparation_failed",request_id=%id,code=%code);
                    }
                    let state = if result.is_ok() { "done" } else { "failed" };
                    let data = root.clone();
                    let saved = tokio::task::spawn_blocking(move || -> rusqlite::Result<()> {
                        let db = db::open(data.join("host.sqlite3"), db::Policy::Preparation)?;
                        db.execute(
                            "UPDATE mission_preparations SET state=?2 WHERE request_id=?1",
                            params![id, state],
                        )?;
                        Ok(())
                    })
                    .await;
                    if !matches!(saved, Ok(Ok(()))) {
                        tracing::error!(event = "proposal_preparation_store_failed");
                    }
                }
            }
            Err(_) => tracing::warn!(event = "proposal_snapshot_unavailable"),
        }
        tokio::select! { _=stop.changed()=>break, _=tokio::time::sleep(std::time::Duration::from_millis(500))=>{} }
    }
}
