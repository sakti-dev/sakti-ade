//! A single structured Leader submission and durable Worker reservations. No Worker launch.
pub(crate) mod adjustment;
pub(crate) mod claims;
mod graph;
#[cfg(test)]
mod race;
pub(crate) mod store;
pub(crate) mod toolkit;
pub(crate) mod trees;

use crate::{
    agents::Agents,
    builds::{self, git},
    lifecycle_contract::WORKER_INSTRUCTIONS,
    plan::Plan,
};
use axum::{
    Json, Router,
    extract::{Path, State, rejection::PathRejection},
    http::{StatusCode as Status, header},
    response::{IntoResponse, Response},
    routing::get,
};
use sakti_protocol::{MissionPhase, PlanTurnErrorCode, SpecificationRevision};
use sakti_runtime_contract::RunPurpose;
use sakti_runtime_contract::prompts;
use serde::Serialize;
use serde_json::json;
use std::{sync::Arc, time::Duration};
use store::{Intent, Lookup, Store, Submission};

#[derive(Clone)]
pub(crate) struct WorkSlices {
    store: Store,
    ports: builds::Ports,
    agents: Agents,
    plan: Plan,
    runtime: crate::harnesses::Harnesses,
}

pub(crate) struct Scheduler {
    pub(crate) store: Store,
    pub(crate) ports: builds::Ports,
}

fn stopping(stop: &git::Stop) -> bool {
    *stop.borrow() || stop.has_changed().is_err()
}

pub(crate) fn router(service: WorkSlices) -> Router {
    Router::new()
        .route(
            "/v1/missions/{id}/work-slices",
            get(current)
                .fallback(|| async { error(Status::METHOD_NOT_ALLOWED, "invalid_request") }),
        )
        .with_state(service)
}

fn response(status: Status, body: impl Serialize) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

fn error(status: Status, code: &str) -> Response {
    response(status, json!({ "code": code }))
}

async fn current(
    State(service): State<WorkSlices>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    let Some(mid) = path.ok().and_then(|p| store::uuid(&p.0)) else {
        return error(Status::BAD_REQUEST, "invalid_request");
    };
    let result = service
        .store
        .db(move |db| {
            let tx = db.transaction()?;
            let mut lookup = store::lookup(&tx, &mid)?;
            if let Lookup::Found(graph) = &mut lookup {
                store::project(&tx, &mid, graph)?;
            }
            Ok(lookup)
        })
        .await;
    match result {
        Ok(Lookup::Found(snapshot)) => response(Status::OK, snapshot),
        Ok(Lookup::MissingMission) => error(Status::NOT_FOUND, "mission_not_found"),
        Ok(Lookup::MissingBuild) => error(Status::NOT_FOUND, "build_not_found"),
        Err(_) => error(Status::SERVICE_UNAVAILABLE, "store_unavailable"),
    }
}

async fn idle(stop: &git::Stop) {
    tokio::select! {
        () = git::stopped(stop.clone()) => {},
        () = tokio::time::sleep(Duration::from_millis(500)) => {},
    }
}

impl WorkSlices {
    pub(crate) fn new(
        builds: &builds::Builds,
        plan: Plan,
        agents: Agents,
        runtime: crate::harnesses::Harnesses,
    ) -> Self {
        Self {
            store: Store(builds.data.clone()),
            ports: builds.ports.clone(),
            agents,
            plan,
            runtime,
        }
    }

    pub(crate) async fn run_pending(self, stop: git::Stop) -> Result<(), String> {
        let scheduler = Scheduler {
            store: self.store.clone(),
            ports: self.ports.clone(),
        };
        tokio::join!(self.generate(&stop), scheduler.pump(&stop));
        Ok(())
    }

    async fn generate(&self, stop: &git::Stop) {
        while !stopping(stop) {
            let intent = match self.store.db(store::begin).await {
                Ok(Some(intent)) => Arc::new(intent),
                Ok(None) => {
                    idle(stop).await;
                    continue;
                }
                Err(_) => {
                    tracing::warn!(event = "work_slice_store_unavailable");
                    idle(stop).await;
                    continue;
                }
            };
            // A storage retry can only repeat the terminal CAS, never the runtime operation.
            let result = self.submit(&intent, stop).await;
            loop {
                let job = intent.clone();
                let outcome = result.clone();
                if self
                    .store
                    .db(move |db| store::finish(db, &job, &outcome))
                    .await
                    .is_ok()
                    || stopping(stop)
                {
                    break;
                }
                idle(stop).await;
            }
        }
    }

    async fn submit(&self, intent: &Intent, stop: &git::Stop) -> Submission {
        let ledger = &intent.ledger;
        let mission = (self.ports.mission)(ledger.mission.clone())
            .await
            .map_err(|_| "planning_failed")?;
        let approved = (self.ports.approved_spec)(ledger.mission.clone(), ledger.revision)
            .await
            .map_err(|_| "planning_failed")?
            .ok_or("planning_failed")?;
        let frozen: SpecificationRevision =
            serde_json::from_str(&ledger.specification).map_err(|_| "planning_failed")?;
        if mission.mission_id != ledger.mission
            || mission.phase != MissionPhase::Build
            || approved != frozen
            || approved.mission_id != ledger.mission
            || approved.revision != ledger.revision
            || mission.projects.len() != ledger.members.len()
        {
            return Err("planning_failed");
        }
        let mut projects = Vec::new();
        for member in &ledger.members {
            let p = mission
                .projects
                .iter()
                .find(|p| p.project_id == member.id && p.base_branch == member.base_branch)
                .ok_or("project_unavailable")?;
            projects.push(json!({
                "project_id":p.project_id, "name":p.name, "base_branch":member.base_branch,
                "base_commit":member.base_commit
            }));
        }
        self.agents
            .validate(mission.leader_selection.clone(), true)
            .await
            .map_err(|_| "planning_failed")?;
        let build = ledger.build.clone();
        let specification = approved.clone();
        let references = self
            .store
            .db(move |db| builds::reference_delivery::approved(db, &build, &specification, None))
            .await
            .map_err(|_| "reference_unavailable")?;
        let context = json!({
            "mission_id":mission.mission_id, "brief":mission.brief,
            "build_id":ledger.build, "specification":approved, "projects":projects,
            "references":references
        });
        let prompt = format!(
            "{}\n\n{WORKER_INSTRUCTIONS}\nApproved context: {context}",
            prompts::with_common(prompts::BUILD_GRAPH)
        );
        if stopping(stop) {
            return Err("host_interrupted");
        }
        let projects: Vec<_> = ledger
            .members
            .iter()
            .map(|member| member.id.clone())
            .collect();
        let result = crate::harnesses::toolkits::Submitted::default();
        let submission = crate::harnesses::toolkits::Submission {
            name: "submit_work_slice_graph",
            description: "Submit the complete Work Slice graph for this approved Build.",
            schema: crate::harnesses::toolkits::work_slice_schema(),
            validate: Arc::new(move |value| {
                graph::parse(&value.to_string(), |id| {
                    projects.iter().any(|project| project == id)
                })
                .is_some()
            }),
            result: result.clone(),
            human_approval: false,
        };
        let (_, outcome) = self
            .plan
            .harness
            .isolated_with(
                mission.leader_selection,
                RunPurpose::Proposal,
                intent.operation.clone(),
                prompt,
                prompts::BUILD_GRAPH_REQUEST,
                stop.clone(),
                |req, _| crate::harnesses::toolkits::submission(&self.runtime, req, submission),
            )
            .await;
        if stopping(stop) {
            return Err("host_interrupted");
        }
        outcome.map_err(|code| match code {
            PlanTurnErrorCode::HostInterrupted => "host_interrupted",
            PlanTurnErrorCode::ReplyTooLarge => "graph_invalid",
            _ => "planning_failed",
        })?;
        let draft = result.get().ok_or("graph_invalid")?;
        let graph = graph::parse(&draft.to_string(), |id| {
            ledger.members.iter().any(|m| m.id == id)
        })
        .ok_or("graph_invalid")?;
        serde_json::to_string(&graph).map_err(|_| "graph_invalid")
    }
}
