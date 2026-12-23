//! Read-only projection of the Mission's integrated and current Worker changes.
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use axum::{
    extract::{Path as Route, Query, State, rejection::PathRejection},
    http::StatusCode,
    response::Response,
};
use reylo::sqlx::{Connection as _, SqliteConnection};
use sakti_mission_diff::{Limits, WorktreeIdentity};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::lifecycle_contract::{ReviewInput, ReviewedProject};

use super::{
    Error, LIMITS, Location, Result, Service, id, onboarding, queries, response, same_common,
    stamp, store, wire,
};

const MAX_WORKERS: usize = 64;
const MAX_ENTRIES: usize = 512;
const PATCH_BUDGET: usize = 1024 * 1024;

#[derive(PartialEq, Eq)]
struct Tree {
    base: String,
    branch: String,
    directory: Option<String>,
    path: Option<PathBuf>,
}

#[derive(PartialEq, Eq)]
struct Project {
    id: String,
    name: String,
    tree: Option<Tree>,
    location: Option<String>,
}

#[derive(PartialEq, Eq)]
struct Worker {
    attempt: String,
    project: String,
    title: String,
    tree: Tree,
}

#[derive(PartialEq, Eq)]
struct Ledger {
    build: Option<String>,
    projects: Vec<Project>,
    workers: Vec<Worker>,
    incomplete: bool,
}

impl Ledger {
    async fn read(db: &mut SqliteConnection, mission_id: &str, scope: &Scope) -> Result<Self> {
        let mut tx = db.begin().await?;
        let build = queries::get_build::Query { mission_id }
            .run(&mut *tx)
            .await?
            .ok_or(Error::MissionNotFound)?
            .build_id;
        let projects = queries::list_projects::Query {
            mission_id,
            build_id: build.as_deref(),
        }
        .run(&mut *tx)
        .await?
        .into_iter()
        .map(|row| {
            let tree = if row.state.as_deref() == Some("ready") {
                Some(Tree {
                    base: row.base_commit.ok_or(Error::StoreUnavailable)?,
                    branch: row.branch.ok_or(Error::StoreUnavailable)?,
                    directory: row.directory_id,
                    path: row.path.map(PathBuf::from),
                })
            } else {
                None
            };
            Ok(Project {
                id: row.project_id,
                name: row.name,
                tree,
                location: row.location,
            })
        })
        .collect::<Result<Vec<_>>>()?;
        let mut workers = match (build.as_deref(), scope) {
            (Some(build), Scope::Mission) => Self::workers(&mut tx, build).await?,
            (Some(build), Scope::Worker(attempt)) => {
                vec![
                    Self::worker(&mut tx, build, attempt)
                        .await?
                        .ok_or(Error::WorktreeUnavailable)?,
                ]
            }
            _ => Vec::new(),
        };
        let incomplete = workers.len() > MAX_WORKERS;
        workers.truncate(MAX_WORKERS);
        tx.commit().await?;
        Ok(Self {
            build,
            projects,
            workers,
            incomplete,
        })
    }

    async fn worker(
        db: &mut SqliteConnection,
        build_id: &str,
        attempt_id: &str,
    ) -> Result<Option<Worker>> {
        let row = queries::get_worker::Query {
            build_id,
            attempt_id,
        }
        .run(db)
        .await?;
        Ok(row.map(|row| Worker {
            attempt: attempt_id.to_owned(),
            project: row.project_id,
            title: row.slice_id,
            tree: Tree {
                base: row.base_commit,
                branch: row.branch,
                directory: row.directory_id,
                path: Some(PathBuf::from(row.path)),
            },
        }))
    }

    async fn workers(db: &mut SqliteConnection, build_id: &str) -> Result<Vec<Worker>> {
        let rows = queries::list_workers::Query {
            build_id,
            limit: (MAX_WORKERS + 1) as i64,
        }
        .run(db)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| Worker {
                attempt: row.attempt_id,
                project: row.project_id,
                title: row.title,
                tree: Tree {
                    base: row.base_commit,
                    branch: row.branch,
                    directory: row.directory_id,
                    path: Some(PathBuf::from(row.path)),
                },
            })
            .collect())
    }
}

struct Reader<'a> {
    service: &'a Service,
    deadline: Instant,
    entries: usize,
    bytes: usize,
}

impl Reader<'_> {
    fn project(
        &mut self,
        project: &Project,
        workers: &[Worker],
        root: &Path,
        reviewed: Option<&ReviewedProject>,
        worker_only: bool,
    ) -> Value {
        let location = project.location.as_deref();
        let changes = if worker_only {
            Err(Error::WorktreeNotReady)
        } else {
            project
                .tree
                .as_ref()
                .ok_or(Error::WorktreeNotReady)
                .and_then(|tree| {
                    let project = id(&project.id)?;
                    self.tree(
                        tree,
                        &root.join("worktrees").join(project),
                        location,
                        reviewed,
                    )
                })
        };
        let status = match &changes {
            Ok(_) => "ready",
            Err(Error::WorktreeNotReady) => "not_ready",
            Err(_) => "unavailable",
        };
        let workers: Vec<_> = workers
            .iter()
            .filter(|worker| worker.project == project.id)
            .map(|worker| {
                let changes = id(&worker.attempt).and_then(|attempt| {
                    self.tree(
                        &worker.tree,
                        &root.join("workers").join(attempt),
                        location,
                        None,
                    )
                });
                json!({
                    "attempt_id": worker.attempt,
                    "title": worker.title,
                    "changes": changes.ok(),
                })
            })
            .collect();
        json!({
            "project_id": project.id,
            "name": project.name,
            "status": status,
            "changes": changes.ok(),
            "workers": workers,
        })
    }

    fn tree(
        &mut self,
        tree: &Tree,
        expected: &Path,
        location: Option<&str>,
        reviewed: Option<&ReviewedProject>,
    ) -> Result<Value> {
        let path = tree
            .path
            .as_deref()
            .filter(|path| path.as_os_str() == expected.as_os_str())
            .ok_or(Error::WorktreeUnavailable)?;
        let location: Location = serde_json::from_str(location.ok_or(Error::WorktreeUnavailable)?)
            .map_err(|_| Error::WorktreeUnavailable)?;
        let (device, inode) = stamp(
            tree.directory
                .as_deref()
                .ok_or(Error::WorktreeUnavailable)?,
        )?;
        let common_id = stamp(&location.common_id)?;
        let identity = WorktreeIdentity {
            canonical_root: path.to_owned(),
            canonical_common_dir: location.common,
            device,
            inode,
            expected_ref: format!("refs/heads/{}", tree.branch),
            build_base_commit: reviewed
                .map_or(&tree.base, |review| &review.target_commit)
                .clone(),
        };
        let timeout = self.deadline.saturating_duration_since(Instant::now());
        if timeout.is_zero() || self.entries == 0 {
            return Err(Error::DiffTimeout);
        }
        if !same_common(&identity, common_id) {
            return Err(Error::WorktreeUnavailable);
        }
        let mut diff = (self.service.reader)(
            &identity,
            Limits {
                timeout,
                max_entries: self.entries,
                max_total_patch_bytes: self.bytes.min(LIMITS.max_total_patch_bytes),
                ..LIMITS
            },
        )?;
        if !same_common(&identity, common_id) {
            return Err(Error::ChangedDuringRead);
        }
        if let Some(review) = reviewed {
            if diff.head_commit != review.mission_commit {
                return Err(Error::ChangedDuringRead);
            }
            for changes in [&mut diff.staged, &mut diff.unstaged, &mut diff.untracked] {
                changes.entries.clear();
                changes.incomplete = false;
            }
        }
        for set in [
            &diff.integrated,
            &diff.staged,
            &diff.unstaged,
            &diff.untracked,
        ] {
            self.entries = self.entries.saturating_sub(set.entries.len());
            for entry in &set.entries {
                if let sakti_mission_diff::ChangeContent::Text { patch, .. } = &entry.content {
                    self.bytes = self.bytes.saturating_sub(patch.len());
                }
            }
        }
        Ok(wire::snapshot(diff))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    attempt: Option<String>,
    review: Option<String>,
}

enum Scope {
    Mission,
    Worker(String),
    Review(String),
}

async fn review_input(
    db: &mut SqliteConnection,
    scope: &Scope,
    build: Option<&str>,
) -> Result<Option<ReviewInput>> {
    let Scope::Review(review_id) = scope else {
        return Ok(None);
    };
    let build_id = build.ok_or(Error::ChangedDuringRead)?;
    let row = queries::get_review::Query {
        build_id,
        review_id,
    }
    .run(db)
    .await?
    .ok_or(Error::ChangedDuringRead)?;
    serde_json::from_str(&row.input_json)
        .map(Some)
        .map_err(|_| Error::DiffFailed)
}

pub(super) async fn snapshot(
    State(service): State<Arc<Service>>,
    path: std::result::Result<Route<String>, PathRejection>,
    Query(selection): Query<Selection>,
) -> Result<Response> {
    let Route(mission) = path.map_err(|_| Error::InvalidRequest)?;
    let mission = id(&mission)?;
    let scope = match (selection.attempt, selection.review) {
        (None, None) => Scope::Mission,
        (Some(attempt), None) => Scope::Worker(id(&attempt)?),
        (None, Some(review)) => Scope::Review(id(&review)?),
        _ => return Err(Error::InvalidRequest),
    };
    let deadline = Instant::now() + LIMITS.timeout;
    let permit = tokio::time::timeout(LIMITS.timeout, service.permits.clone().acquire_owned())
        .await
        .map_err(|_| Error::DiffTimeout)?
        .map_err(|_| Error::DiffFailed)?;
    tokio::spawn(async move {
        let _permit = permit;
        let mut db = store::connect(&service.data).await?;
        if matches!(scope, Scope::Mission)
            && let Some(snapshot) =
                onboarding::git_snapshot(&mut db, &service, &mission, deadline).await?
        {
            return Ok(response(StatusCode::OK, snapshot));
        }
        let before = Ledger::read(&mut db, &mission, &scope).await?;
        let review = review_input(&mut db, &scope, before.build.as_deref()).await?;
        if let Some(review) = &review
            && (review.build.mission_id != mission
                || review.projects.len() != before.projects.len()
                || before.projects.iter().any(|project| {
                    !review
                        .projects
                        .iter()
                        .any(|reviewed| reviewed.project_id == project.id)
                }))
        {
            return Err(Error::ChangedDuringRead);
        }
        let root = service.data.join("missions").join(&mission);
        let worker_only = matches!(scope, Scope::Worker(_));
        let (before, review, projects) = tokio::task::spawn_blocking(move || {
            let mut reader = Reader {
                service: &service,
                deadline,
                entries: MAX_ENTRIES,
                bytes: PATCH_BUDGET,
            };
            let projects: Vec<_> = before
                .projects
                .iter()
                .filter(|project| {
                    !worker_only
                        || before
                            .workers
                            .iter()
                            .any(|worker| worker.project == project.id)
                })
                .filter_map(|project| {
                    let reviewed = if let Some(review) = &review {
                        Some(
                            review
                                .projects
                                .iter()
                                .find(|entry| entry.project_id == project.id)?,
                        )
                    } else {
                        None
                    };
                    Some(reader.project(project, &before.workers, &root, reviewed, worker_only))
                })
                .collect();
            (before, review, projects)
        })
        .await
        .map_err(|_| Error::DiffFailed)?;
        if before != Ledger::read(&mut db, &mission, &scope).await?
            || review != review_input(&mut db, &scope, before.build.as_deref()).await?
        {
            return Err(Error::ChangedDuringRead);
        }
        Ok(response(
            StatusCode::OK,
            json!({"mission_id": mission, "projects": projects, "incomplete": before.incomplete}),
        ))
    })
    .await
    .map_err(|_| Error::DiffFailed)?
}
