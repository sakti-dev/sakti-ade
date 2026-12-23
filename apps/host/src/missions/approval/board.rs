//! Read-only board projection. Commands continue to use the lifecycle routes.
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::{
    LeaderAttemptStatus, MissionCard, MissionCardProject, MissionCardStatus as Status,
    MissionColumn as Column, MissionPhase as Phase, OnboardingMission, OnboardingWorkflow,
};

use super::{Res, store};

pub(super) async fn card(db: &mut SqliteConnection, id: &str) -> Res<MissionCard> {
    let mission = store::mission(db, id).await?;
    let (column, status) = match mission.phase {
        Phase::Onboarding => return Err(super::Code("store_unavailable")),
        Phase::Specify => (
            Column::Todo,
            if matches!(
                mission.leader_attempt.status,
                LeaderAttemptStatus::Failed | LeaderAttemptStatus::Interrupted
            ) {
                Status::Blocked
            } else {
                specify_status(db, id).await?
            },
        ),
        Phase::Build | Phase::Verify => (
            Column::InProgress,
            progress_status(db, id, mission.phase).await?,
        ),
        Phase::InReview => (Column::InReview, merge_status(db, id).await?),
        Phase::Done => (Column::Done, Status::Done),
    };
    Ok(MissionCard {
        mission_id: mission.mission_id,
        title: mission.brief.title,
        projects: mission
            .projects
            .into_iter()
            .map(|project| MissionCardProject {
                project_id: project.project_id,
                name: project.name,
            })
            .collect(),
        phase: mission.phase,
        column,
        status,
        needs_attention: matches!(
            status,
            Status::AwaitingSpecApproval
                | Status::ReadyToBuild
                | Status::AwaitingPermission
                | Status::ResumeRequired
                | Status::ReadyToMerge
                | Status::MergeConflict
                | Status::Blocked
        ),
    })
}

async fn specify_status(db: &mut SqliteConnection, id: &str) -> Res<Status> {
    let (revision, approved): (Option<u32>, Option<u32>) = sqlx::query_as(
        "SELECT g.spec_revision,g.approved_revision FROM mission_approvals a
         LEFT JOIN mission_delivery_gate g USING(mission_id) WHERE a.mission_id=?",
    )
    .bind(id)
    .fetch_one(db)
    .await?;
    Ok(match revision {
        None => Status::Specifying,
        Some(_) if revision == approved => Status::ReadyToBuild,
        Some(_) => Status::AwaitingSpecApproval,
    })
}

async fn progress_status(db: &mut SqliteConnection, id: &str, phase: Phase) -> Res<Status> {
    let (parked, blocker, preparation, verify_failed, permission, worker_blocked): (bool, Option<String>, String, bool, bool, bool) = sqlx::query_as(
        "SELECT coalesce(s.resume_required,0),s.blocker,b.state,
            coalesce((SELECT state IN ('failed','interrupted') FROM verify_runs
                      WHERE review_id=s.review_id ORDER BY seq DESC LIMIT 1),0),
            EXISTS(SELECT 1 FROM worker_live_actions p
                   JOIN lifecycle_current_workers w USING(attempt_id)
                   WHERE w.build_id=g.build_id AND p.decision IS NULL AND p.automatic=0)
               OR EXISTS(SELECT 1 FROM lifecycle_current_workers x
                   JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
                   JOIN worker_control k USING(attempt_id)
                   JOIN worker_permissions p USING(attempt_id,permission_id)
                   WHERE w.build_id=g.build_id AND w.state='waiting_permission' AND p.decision IS NULL),
            EXISTS(SELECT 1 FROM lifecycle_current_workers x
                   JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
                   WHERE w.build_id=g.build_id AND w.state IN ('paused','interrupted','failed','needs_attention'))
         FROM mission_delivery_gate g JOIN build_authorizations b USING(build_id,mission_id)
         LEFT JOIN lifecycle_state s USING(build_id)
         WHERE g.mission_id=?",
    ).bind(id).fetch_one(db).await?;
    Ok(match (phase, blocker.as_deref()) {
        _ if parked => Status::ResumeRequired,
        _ if permission => Status::AwaitingPermission,
        _ if verify_failed
            || worker_blocked
            || matches!(preparation.as_str(), "failed" | "interrupted") =>
        {
            Status::Blocked
        }
        (_, Some(reason)) if reason != "verify_rework" => Status::Blocked,
        (Phase::Verify, _) => Status::Verifying,
        _ => Status::Building,
    })
}

async fn merge_status(db: &mut SqliteConnection, id: &str) -> Res<Status> {
    let (blocker, state, reason): (Option<String>, Option<String>, Option<String>) =
        sqlx::query_as(
            "SELECT s.blocker,o.state,o.reason FROM mission_delivery_gate g
         JOIN lifecycle_state s USING(build_id)
         LEFT JOIN mission_merge_operations o ON o.seq=(
           SELECT max(seq) FROM mission_merge_operations
           WHERE build_id=s.build_id AND review_id=s.review_id)
         WHERE g.mission_id=?",
        )
        .bind(id)
        .fetch_one(db)
        .await?;
    Ok(
        match (blocker.as_deref(), state.as_deref(), reason.as_deref()) {
            (Some("merge_active"), _, _) | (_, Some("queued" | "running" | "recovering"), _) => {
                Status::Merging
            }
            (_, Some("needs_attention"), Some("merge_conflict")) => Status::MergeConflict,
            (Some(_), _, _) | (_, Some("needs_attention"), _) => Status::Blocked,
            _ => Status::ReadyToMerge,
        },
    )
}

pub(crate) async fn installed(db: &mut SqliteConnection) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='onboarding_missions')",
    ).fetch_one(db).await
}

pub(crate) async fn detail(
    db: &mut SqliteConnection,
    id: &str,
) -> sqlx::Result<Option<OnboardingMission>> {
    if !installed(db).await? {
        return Ok(None);
    }
    Ok(projection(db, id)
        .await?
        .map(|(project, state)| OnboardingMission {
            mission_id: id.into(),
            workflow: OnboardingWorkflow::Onboarding,
            phase: if state.as_deref() == Some("done") {
                Phase::Done
            } else {
                Phase::Onboarding
            },
            title: "Project Onboarding".into(),
            project,
        }))
}

async fn projection(
    db: &mut SqliteConnection,
    id: &str,
) -> sqlx::Result<Option<(MissionCardProject, Option<String>)>> {
    let row: Option<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT p.project_id,p.name,json_extract(s.document,'$.state')
         FROM onboarding_missions m JOIN projects p USING(project_id)
         LEFT JOIN project_onboarding s USING(project_id) WHERE m.mission_id=?",
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(project_id, name, state)| (MissionCardProject { project_id, name }, state)))
}

pub(crate) async fn onboarding_card(
    db: &mut SqliteConnection,
    id: &str,
) -> sqlx::Result<MissionCard> {
    let (project, state) = projection(db, id).await?.ok_or(sqlx::Error::RowNotFound)?;
    let (phase, column, status, needs_attention) = match state.as_deref() {
        Some("done") => (Phase::Done, Column::Done, Status::Done, false),
        Some("ready") => (
            Phase::Onboarding,
            Column::InProgress,
            Status::AwaitingOnboardingApproval,
            true,
        ),
        Some("failed") => (Phase::Onboarding, Column::InProgress, Status::Blocked, true),
        other => (
            Phase::Onboarding,
            Column::InProgress,
            Status::Onboarding,
            other != Some("running"),
        ),
    };
    Ok(MissionCard {
        mission_id: id.into(),
        title: "Project Onboarding".into(),
        projects: vec![project],
        phase,
        column,
        status,
        needs_attention,
    })
}
