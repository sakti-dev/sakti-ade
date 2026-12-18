//! Read-only board projection. Commands continue to use the lifecycle routes.
use rusqlite::{Connection, OptionalExtension};
use sakti_protocol::{
    LeaderAttemptStatus, MissionCard, MissionCardProject, MissionCardStatus as Status,
    MissionColumn as Column, MissionPhase as Phase, OnboardingMission, OnboardingWorkflow,
};

use super::{Res, store};

pub(super) fn card(db: &Connection, id: &str) -> Res<MissionCard> {
    let mission = store::mission(db, id)?;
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
                specify_status(db, id)?
            },
        ),
        Phase::Build | Phase::Verify => {
            (Column::InProgress, progress_status(db, id, mission.phase)?)
        }
        Phase::InReview => (Column::InReview, merge_status(db, id)?),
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

fn specify_status(db: &Connection, id: &str) -> Res<Status> {
    let (revision, approved): (Option<u32>, Option<u32>) = db.query_row(
        "SELECT g.spec_revision,g.approved_revision FROM mission_approvals a
         LEFT JOIN mission_delivery_gate g USING(mission_id) WHERE a.mission_id=?",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(match revision {
        None => Status::Specifying,
        Some(_) if revision == approved => Status::ReadyToBuild,
        Some(_) => Status::AwaitingSpecApproval,
    })
}

fn progress_status(db: &Connection, id: &str, phase: Phase) -> Res<Status> {
    let (parked, blocker, preparation, verify_failed, permission, worker_blocked) = db.query_row(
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
        [id],
        |row| Ok((row.get::<_, bool>(0)?, row.get::<_, Option<String>>(1)?,
            row.get::<_, String>(2)?, row.get::<_, bool>(3)?, row.get::<_, bool>(4)?,
            row.get::<_, bool>(5)?)),
    )?;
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

fn merge_status(db: &Connection, id: &str) -> Res<Status> {
    let (blocker, state, reason): (Option<String>, Option<String>, Option<String>) = db.query_row(
        "SELECT s.blocker,o.state,o.reason FROM mission_delivery_gate g
         JOIN lifecycle_state s USING(build_id)
         LEFT JOIN mission_merge_operations o ON o.seq=(
           SELECT max(seq) FROM mission_merge_operations
           WHERE build_id=s.build_id AND review_id=s.review_id)
         WHERE g.mission_id=?",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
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

pub(crate) fn installed(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='onboarding_missions')",
        [],
        |row| row.get(0),
    )
}

pub(crate) fn detail(db: &Connection, id: &str) -> rusqlite::Result<Option<OnboardingMission>> {
    if !installed(db)? {
        return Ok(None);
    }
    Ok(
        projection(db, id)?.map(|(project, state)| OnboardingMission {
            mission_id: id.into(),
            workflow: OnboardingWorkflow::Onboarding,
            phase: if state.as_deref() == Some("done") {
                Phase::Done
            } else {
                Phase::Onboarding
            },
            title: "Project Onboarding".into(),
            project,
        }),
    )
}

fn projection(
    db: &Connection,
    id: &str,
) -> rusqlite::Result<Option<(MissionCardProject, Option<String>)>> {
    db.query_row(
        "SELECT p.project_id,p.name,json_extract(s.document,'$.state')
         FROM onboarding_missions m JOIN projects p USING(project_id)
         LEFT JOIN project_onboarding s USING(project_id) WHERE m.mission_id=?",
        [id],
        |row| {
            Ok((
                MissionCardProject {
                    project_id: row.get(0)?,
                    name: row.get(1)?,
                },
                row.get(2)?,
            ))
        },
    )
    .optional()
}

pub(crate) fn onboarding_card(db: &Connection, id: &str) -> rusqlite::Result<MissionCard> {
    let (project, state) = projection(db, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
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
