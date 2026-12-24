use super::{
    Scheduler,
    claims::{Candidate, Job},
    stopping, store,
};
use crate::builds::{
    directory::Dir,
    freeze,
    git::{self, G, Location, Stop},
    prepare::{registration, verify, verify_identity},
};
use reylo::sqlx;
use sakti_protocol::{BuildPreparationError as E, BuildWorktree, WorktreePreparationStatus};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) fn path(root: &Path, mission: &str, attempt: &str) -> PathBuf {
    root.join("missions")
        .join(mission)
        .join("workers")
        .join(attempt)
}

pub(crate) fn mission_path(root: &Path, mission: &str, project: &str) -> PathBuf {
    root.join("missions")
        .join(mission)
        .join("worktrees")
        .join(project)
}

fn worktree(target: &Candidate) -> G<BuildWorktree> {
    let member = target.member().ok_or(E::ProjectUnavailable)?;
    Ok(BuildWorktree {
        project_id: member.id.clone(),
        base_branch: member.base_branch.clone(),
        base_commit: member.base_commit.clone(),
        branch: member.branch.clone(),
        path: Some(member.path.clone()),
        status: WorktreePreparationStatus::Ready,
        error_code: None,
    })
}

impl Scheduler {
    async fn location(&self, target: &Candidate, stop: &Stop) -> G<Location> {
        let member = target.member().ok_or(E::ProjectUnavailable)?;
        let expected: Location =
            serde_json::from_str(&member.location).map_err(|_| E::ProjectUnavailable)?;
        let root = tokio::select! {
            () = git::stopped(stop.clone()) => return Err(E::HostInterrupted),
            root = (self.ports.project_location)(member.id.clone()) => root.map_err(|_| E::ProjectUnavailable)?,
        };
        if git::location(root, stop).await? != expected {
            return Err(E::ProjectUnavailable);
        }
        Ok(expected)
    }

    pub(crate) async fn pin(&self, target: &Candidate, stop: &Stop) -> G<String> {
        let loc = self.location(target, stop).await?;
        let member = target.member().ok_or(E::ProjectUnavailable)?;
        let tree = self
            .store
            .0
            .join("missions")
            .join(&target.ledger.mission)
            .join("worktrees")
            .join(&member.id);
        if tree != Path::new(&member.path) {
            return Err(E::WorktreeChanged);
        }
        verify_identity(&loc, &tree, &worktree(target)?, &member.directory_id, stop).await?;
        // Exactly one tip capture. Nothing below this line (including crash recovery)
        // resolves the Mission ref again for this attempt.
        let tip = git::tip(&loc.root, &format!("refs/heads/{}", member.branch), stop).await?;
        // Max Parallel may not cut a Worker worktree until the checked Contract
        // Freeze receipt proves the Mission branch still starts from that commit.
        let mut db = self
            .store
            .connect(crate::db::Policy::Worker)
            .await
            .map_err(|_| E::GitFailed)?;
        freeze::dispatch_gate(
            &mut db,
            &target.ledger.mission,
            &target.ledger.build,
            &member.id,
            &tip,
            stop,
        )
        .await
        .map_err(|_| E::WorktreeChanged)?;
        drop(db);
        Ok(tip)
    }

    async fn stamp(&self, job: &Job, stamp: String) -> sqlx::Result<()> {
        let saved = job.clone();
        self.store
            .write(crate::db::Policy::Worker, async move |tx| {
                let target = &saved.target;
                if store::ledger_sqlx(tx, &target.ledger.build).await?.as_ref()
                    != Some(&target.ledger)
                    || sqlx::query(
                        "UPDATE slice_attempts SET directory_id=?
                     WHERE attempt_id=? AND build_id=? AND slice_id=? AND path=? AND branch=?
                       AND base_commit=? AND state='preparing' AND directory_id IS NULL",
                    )
                    .bind(&stamp)
                    .bind(&saved.attempt.attempt_id)
                    .bind(&target.ledger.build)
                    .bind(&target.slice)
                    .bind(&saved.attempt.path)
                    .bind(&saved.attempt.branch)
                    .bind(&saved.attempt.base_commit)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected()
                        != 1
                {
                    return Err(store::invalid_query());
                }
                Ok(())
            })
            .await
    }

    pub(crate) async fn prepare(&self, job: Job, stop: &Stop) -> sqlx::Result<()> {
        let outcome = self.reconcile(&job, stop).await;
        if stopping(stop) || matches!(outcome, Err(E::HostInterrupted)) {
            // Keep the same reservation. Startup will inspect Git rather than replay a command.
            return Ok(());
        }
        let (state, error) = match outcome {
            Ok(()) if job.prepared => return Ok(()),
            Ok(()) => ("prepared", None),
            Err(E::ProjectUnavailable) => ("needs_attention", Some("project_unavailable")),
            Err(E::GitFailed) => ("needs_attention", Some("preparation_failed")),
            Err(_) => ("needs_attention", Some("needs_attention")),
        };
        let warm = (state == "prepared").then(|| {
            (
                job.target.member().map(|member| member.id.clone()),
                PathBuf::from(&job.attempt.path),
            )
        });
        self.store
            .write(crate::db::Policy::Worker, async move |tx| {
                if job.prepared
                    && store::installed_sqlx(tx).await?
                    && sqlx::query_scalar::<_, bool>(
                        "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts WHERE attempt_id=?)",
                    )
                    .bind(&job.attempt.attempt_id)
                    .fetch_one(&mut *tx)
                    .await?
                {
                    return Ok(());
                }
                let previous = if job.prepared {
                    "prepared"
                } else {
                    "preparing"
                };
                if sqlx::query(
                    "UPDATE slice_attempts SET state=?,error_code=? WHERE attempt_id=? AND state=?",
                )
                .bind(state)
                .bind(error)
                .bind(&job.attempt.attempt_id)
                .bind(previous)
                .execute(&mut *tx)
                .await?
                .rows_affected()
                    != 1
                {
                    return Err(store::invalid_query());
                }
                Ok(())
            })
            .await?;
        if let (Some(warm_indexes), Some((Some(project), path))) = (self.warm_indexes.get(), warm) {
            warm_indexes(project, path);
        }
        Ok(())
    }

    async fn reconcile(&self, job: &Job, stop: &Stop) -> G<()> {
        let a = &job.attempt;
        let loc = self.location(&job.target, stop).await?;
        let member = job.target.member().ok_or(E::ProjectUnavailable)?;
        if job.target.slice == "builder" && a.branch == member.branch {
            let tree = mission_path(&self.store.0, &job.target.ledger.mission, &member.id);
            if tree != Path::new(&a.path)
                || a.path != member.path
                || a.directory_id.as_deref() != Some(member.directory_id.as_str())
            {
                return Err(E::WorktreeChanged);
            }
            return verify_identity(
                &loc,
                &tree,
                &worktree(&job.target)?,
                &member.directory_id,
                stop,
            )
            .await;
        }
        let tree = path(&self.store.0, &job.target.ledger.mission, &a.attempt_id);
        if tree != Path::new(&a.path)
            || tree.starts_with(&loc.root)
            || tree.starts_with(&loc.common)
            || loc.root.starts_with(&tree)
        {
            return Err(E::PathTaken);
        }
        let mut worker = worktree(&job.target)?;
        worker.branch.clone_from(&a.branch);
        worker.base_commit.clone_from(&a.base_commit);
        worker.path = Some(a.path.clone());
        let registered = registration(&loc, &tree, &worker, stop).await?;
        let branch = format!("refs/heads/{}", a.branch);
        let stamp = match &a.directory_id {
            Some(stamp) => stamp.clone(),
            None => {
                if job.prepared || registered || !git::missing_ref(&loc.root, &branch, stop).await?
                {
                    return Err(E::BranchTaken);
                }
                // mkdir is exclusive even for an empty foreign directory. A crash
                // between mkdir and stamp leaves an ambiguous artifact, never adopted.
                let parent = Dir::walk(tree.parent().ok_or(E::PathTaken)?, true)?;
                let dir = parent.reserve(&a.attempt_id)?;
                let identity = dir.identity()?;
                self.stamp(job, identity.clone())
                    .await
                    .map_err(|_| E::WorktreeChanged)?;
                identity
            }
        };
        if git::exact(&tree).is_err() || git::stamp(&tree)? != stamp {
            return Err(E::WorktreeChanged);
        }
        if !registered {
            if job.prepared || !git::missing_ref(&loc.root, &branch, stop).await? {
                return Err(E::WorktreeChanged);
            }
            git::no_filters(&loc.root, stop).await?;
            let owned = Dir::walk(&tree, false)?;
            if owned.identity()? != stamp
                || fs::read_dir(&tree)
                    .map_err(|_| E::PathTaken)?
                    .next()
                    .is_some()
            {
                return Err(E::WorktreeChanged);
            }
            git::run(
                &loc.root,
                &[
                    "worktree",
                    "add",
                    "--no-track",
                    "-b",
                    &a.branch,
                    "--",
                    &a.path,
                    &a.base_commit,
                ],
                stop,
            )
            .await?;
        }
        verify(&loc, &tree, &worker, &stamp, stop).await
    }
}
