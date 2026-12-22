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
use rusqlite::{Connection, OptionalExtension, params};
use sakti_mission_diff::{Limits, WorktreeIdentity};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::lifecycle_contract::{ReviewInput, ReviewedProject};

use super::{
    Error, LIMITS, Location, Result, Service, id, onboarding, response, same_common, stamp, store,
    wire,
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
    fn read(db: &Connection, mission: &str, scope: &Scope) -> Result<Self> {
        let tx = db.unchecked_transaction()?;
        let build = tx
            .query_row(
                "SELECT g.build_id FROM mission_approvals a
                   LEFT JOIN mission_delivery_gate g USING(mission_id)
                  WHERE a.mission_id=?1",
                [mission],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .ok_or(Error::MissionNotFound)?;
        let projects = {
            let mut statement = tx.prepare(
                "SELECT p.project_id, coalesce(json_extract(p.project_json,'$.name'),p.project_id),
                        m.state, m.base_commit, m.branch, m.directory_id, m.path, m.location
                   FROM mission_members p
                   LEFT JOIN build_members m ON m.build_id=?2 AND m.project_id=p.project_id
                  WHERE p.mission_id=?1 ORDER BY p.ordinal",
            )?;
            statement
                .query_map(params![mission, build], |row| {
                    let ready = row.get::<_, Option<String>>(2)?.as_deref() == Some("ready");
                    Ok(Project {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        tree: if ready {
                            Some(Tree {
                                base: row.get(3)?,
                                branch: row.get(4)?,
                                directory: row.get(5)?,
                                path: row.get::<_, Option<String>>(6)?.map(PathBuf::from),
                            })
                        } else {
                            None
                        },
                        location: row.get(7)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut workers = match (build.as_deref(), scope) {
            (Some(build), Scope::Mission) => Self::workers(&tx, build)?,
            (Some(build), Scope::Worker(attempt)) => {
                vec![Self::worker(&tx, build, attempt)?.ok_or(Error::WorktreeUnavailable)?]
            }
            _ => Vec::new(),
        };
        let incomplete = workers.len() > MAX_WORKERS;
        workers.truncate(MAX_WORKERS);
        tx.commit()?;
        Ok(Self {
            build,
            projects,
            workers,
            incomplete,
        })
    }

    fn worker(db: &Connection, build: &str, attempt: &str) -> Result<Option<Worker>> {
        let row = db
            .query_row(
                "SELECT project_id,slice_id,base_commit,branch,directory_id,path
               FROM lifecycle_worker_attempts WHERE build_id=?1 AND attempt_id=?2
              UNION ALL
             SELECT project_id,slice_id,base_commit,branch,directory_id,path
               FROM slice_attempts WHERE build_id=?1 AND attempt_id=?2 AND state='prepared'
              LIMIT 1",
                params![build, attempt],
                |row| {
                    Ok(Worker {
                        attempt: attempt.to_owned(),
                        project: row.get(0)?,
                        title: row.get(1)?,
                        tree: Tree {
                            base: row.get(2)?,
                            branch: row.get(3)?,
                            directory: row.get(4)?,
                            path: row.get::<_, Option<String>>(5)?.map(PathBuf::from),
                        },
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    fn workers(db: &Connection, build: &str) -> Result<Vec<Worker>> {
        let mut query = db.prepare(
            "WITH candidates AS (
                 SELECT w.attempt_id,w.project_id,w.slice_id,w.base_commit,w.branch,w.directory_id,w.path
                   FROM lifecycle_current_workers c
                   JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
                  WHERE c.build_id=?1
                 UNION ALL
                 SELECT a.attempt_id,a.project_id,a.slice_id,a.base_commit,a.branch,a.directory_id,a.path
                   FROM slice_attempts a
                  WHERE a.build_id=?1 AND a.state='prepared'
                    AND NOT EXISTS (SELECT 1 FROM lifecycle_current_workers c
                                     WHERE c.build_id=a.build_id AND c.slice_id=a.slice_id)
             ), declarations AS (
                 SELECT entry.value FROM slice_generations g, json_each(g.graph,'$.slices') entry
                  WHERE g.build_id=?1
                 UNION ALL
                 SELECT entry.value FROM lifecycle_rework r, json_each(r.graph_json) entry
                  WHERE r.build_id=?1
                 UNION ALL
                 SELECT entry.value FROM toolkit_slice_changes t, json_each(t.replacements) entry
                  WHERE t.build_id=?1 AND t.action='split'
             )
             SELECT c.attempt_id,c.project_id,
                    coalesce((SELECT json_extract(value,'$.title') FROM declarations
                               WHERE json_extract(value,'$.id')=c.slice_id LIMIT 1),c.slice_id),
                    c.base_commit,c.branch,c.directory_id,c.path
               FROM candidates c
              WHERE NOT EXISTS (SELECT 1 FROM lifecycle_integrations i
                                 WHERE i.build_id=?1 AND i.attempt_id=c.attempt_id)
              ORDER BY c.project_id,c.slice_id,c.attempt_id LIMIT ?2",
        )?;
        let rows = query.query_map(params![build, (MAX_WORKERS + 1) as i64], |row| {
            Ok(Worker {
                attempt: row.get(0)?,
                project: row.get(1)?,
                title: row.get(2)?,
                tree: Tree {
                    base: row.get(3)?,
                    branch: row.get(4)?,
                    directory: row.get(5)?,
                    path: row.get::<_, Option<String>>(6)?.map(PathBuf::from),
                },
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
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

fn review_input(
    db: &Connection,
    scope: &Scope,
    build: Option<&str>,
) -> Result<Option<ReviewInput>> {
    let Scope::Review(review) = scope else {
        return Ok(None);
    };
    let bytes: String = db
        .query_row(
            "SELECT r.input_json FROM lifecycle_state s
           JOIN lifecycle_reviews r USING(build_id,review_id)
          WHERE s.build_id=?1 AND s.review_id=?2 AND s.phase='in_review'",
            params![build, review],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(Error::ChangedDuringRead)?;
    serde_json::from_str(&bytes)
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
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let db = store::connect(&service.data)?;
        if matches!(scope, Scope::Mission)
            && let Some(snapshot) = onboarding::git_snapshot(&db, &service, &mission, deadline)?
        {
            return Ok(response(StatusCode::OK, snapshot));
        }
        let before = Ledger::read(&db, &mission, &scope)?;
        let review = review_input(&db, &scope, before.build.as_deref())?;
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
                !matches!(scope, Scope::Worker(_))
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
                Some(reader.project(
                    project,
                    &before.workers,
                    &root,
                    reviewed,
                    matches!(scope, Scope::Worker(_)),
                ))
            })
            .collect();
        if before != Ledger::read(&db, &mission, &scope)?
            || review != review_input(&db, &scope, before.build.as_deref())?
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
