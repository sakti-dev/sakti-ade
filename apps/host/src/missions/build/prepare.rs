use super::{
    Builds, DB, Res,
    directory::Dir,
    git::{self, G, Stop},
    store,
};
use reylo::sqlx;
use sakti_protocol::{
    BuildPreparation, BuildPreparationError as E, BuildWorktree, SpecificationRevision,
    WorktreePreparationStatus as S,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) async fn registration(
    loc: &git::Location,
    tree: &Path,
    p: &BuildWorktree,
    stop: &Stop,
) -> G<bool> {
    let list = git::run(&loc.root, &["worktree", "list", "--porcelain", "-z"], stop).await?;
    let path = tree.to_str().ok_or(E::PathTaken)?;
    let heading = format!("worktree {path}");
    let branch = format!("branch refs/heads/{}", p.branch);
    let head = format!("HEAD {}", p.base_commit);
    let mut fields = list.split(|&b| b == 0);
    let mut found = false;
    while let Some(first) = fields.next() {
        if first.is_empty() {
            continue;
        }
        let mut branch_ok = false;
        let mut head_ok = false;
        let mut unsafe_state = false;
        for f in fields.by_ref().take_while(|v| !v.is_empty()) {
            branch_ok |= f == branch.as_bytes();
            head_ok |= f == head.as_bytes();
            unsafe_state |= f.starts_with(b"prunable") || f.starts_with(b"locked");
        }
        if first == heading.as_bytes() {
            if found || !branch_ok || !head_ok || unsafe_state {
                return Err(E::WorktreeChanged);
            }
            found = true;
        } else if branch_ok {
            return Err(E::BranchTaken);
        }
    }
    Ok(found)
}

pub(crate) async fn verify_identity(
    loc: &git::Location,
    tree: &Path,
    p: &BuildWorktree,
    stamp: &str,
    stop: &Stop,
) -> G<()> {
    if git::exact(tree).is_err() || git::stamp(tree)? != stamp {
        return Err(E::WorktreeChanged);
    }
    let w = git::location(tree.to_owned(), stop).await?;
    if w.common != loc.common {
        return Err(E::WorktreeChanged);
    }
    let admin = PathBuf::from(git::text(tree, &["rev-parse", "--absolute-git-dir"], stop).await?);
    if git::exact(&admin).is_err() || admin.parent() != Some(loc.common.join("worktrees").as_path())
    {
        return Err(E::WorktreeChanged);
    }
    let expected = tree.join(".git");
    let back = fs::read_link(admin.join("gitdir"));
    if back.is_ok() || !fs::symlink_metadata(&expected).is_ok_and(|m| m.is_file()) {
        return Err(E::WorktreeChanged);
    }
    let backlink = fs::symlink_metadata(admin.join("gitdir")).map_err(|_| E::WorktreeChanged)?;
    if !backlink.is_file() || backlink.len() > 8192 {
        return Err(E::WorktreeChanged);
    }
    let actual = fs::read_to_string(admin.join("gitdir")).map_err(|_| E::WorktreeChanged)?;
    let actual = Path::new(actual.strip_suffix('\n').unwrap_or(&actual));
    let actual = if actual.is_absolute() {
        actual.to_owned()
    } else {
        admin.join(actual)
    };
    if actual.canonicalize().ok().as_deref() != Some(expected.as_path()) {
        return Err(E::WorktreeChanged);
    }
    if git::text(tree, &["symbolic-ref", "--quiet", "HEAD"], stop).await?
        != format!("refs/heads/{}", p.branch)
    {
        return Err(E::WorktreeChanged);
    }
    Ok(())
}

pub(crate) async fn verify(
    loc: &git::Location,
    tree: &Path,
    p: &BuildWorktree,
    stamp: &str,
    stop: &Stop,
) -> G<()> {
    verify_identity(loc, tree, p, stamp, stop).await?;
    if !registration(loc, tree, p, stop).await?
        || git::text(tree, &["rev-parse", "--verify", "HEAD"], stop).await? != p.base_commit
    {
        return Err(E::WorktreeChanged);
    }
    git::no_filters(tree, stop).await?;
    if !git::run(
        tree,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
        stop,
    )
    .await?
    .is_empty()
    {
        return Err(E::WorktreeChanged);
    }
    Ok(())
}

impl Builds {
    pub(crate) async fn run_pending(&self, stop: Stop) -> Result<(), String> {
        let _owner = self.worker.try_lock().map_err(|_| "build_in_progress")?;
        // One startup audit reconciles existing ready worktrees. Failed/interrupted authorizations
        // are never implicitly retried. Within one run, ready members are verified but never recreated.
        let mut audit_cursor = Some(0_i64);
        loop {
            if *stop.borrow() {
                return Ok(());
            }
            let sql = if audit_cursor.is_some() {
                "SELECT rowid,mission_id FROM build_authorizations
                 WHERE rowid>? AND state IN ('preparing','ready') ORDER BY rowid LIMIT 1"
            } else {
                "SELECT rowid,mission_id FROM build_authorizations
                 WHERE rowid>? AND state='preparing' ORDER BY rowid LIMIT 1"
            };
            let mut db = store::connect_sqlx(&self.data)
                .await
                .map_err(|_| "store_unavailable")?;
            let next: Option<(i64, String)> = sqlx::query_as(sql)
                .bind(audit_cursor.unwrap_or(0))
                .fetch_optional(&mut db)
                .await
                .map_err(|_| "store_unavailable")?;
            drop(db);
            if let Some((sequence, mission)) = next {
                if audit_cursor.is_some() {
                    audit_cursor = Some(sequence);
                }
                if let Err(error) = self.prepare(&mission, &stop).await {
                    tracing::error!(event = "build_preparation_failed", mission_id = %mission, code = ?error);
                    return Err("store_unavailable".into());
                }
            } else if audit_cursor.take().is_some() {
                // Do not race recovered Worker claims against the startup Mission audit.
                self.audited.send_replace(true);
            } else {
                tokio::select! {
                    () = self.wake.notified() => {},
                    () = git::stopped(stop.clone()) => return Ok(()),
                }
            }
        }
    }
    async fn prepare(&self, mid: &str, stop: &Stop) -> Res<()> {
        let _lock = self.merge_lock(mid).lock_owned().await;
        let b = self
            .current(mid.to_owned())
            .await
            .map_err(|_| DB)?
            .ok_or(DB)?;
        if super::id(mid).ok().as_deref() != Some(mid)
            || super::id(&b.build_id).ok().as_ref() != Some(&b.build_id)
            || b.projects.is_empty()
            || b.projects.len() > 8
            || b.projects.iter().any(|p| {
                super::id(&p.project_id).ok().as_ref() != Some(&p.project_id)
                    || p.branch != format!("sakti/m/{mid}/{}", p.project_id)
                    || !git::oid(&p.base_commit)
                    || !git::branch(&p.base_branch)
            })
        {
            return Err(DB);
        }
        let bid = b.build_id.clone();
        let spec = self.write(move |tx| Box::pin(async move {
            // State must not claim "ready" while a previously ready member is being audited.
            sqlx::query("UPDATE build_authorizations SET state='preparing',error=NULL WHERE build_id=? AND state='ready'")
                .bind(&bid)
                .execute(&mut *tx)
                .await?;
            let raw: String = sqlx::query_scalar("SELECT specification FROM build_authorizations WHERE build_id=?")
                .bind(bid)
                .fetch_one(tx)
                .await?;
            serde_json::from_str::<SpecificationRevision>(&raw).map_err(|_| DB)
        })).await?;
        if spec.mission_id != mid || spec.revision != b.specification_revision {
            return Err(DB);
        }
        tracing::info!(event = "build_preparation_started", mission_id = mid, build_id = %b.build_id,
            revision = b.specification_revision, project_count = b.projects.len());
        let mut interrupted = false;
        for p in &b.projects {
            if *stop.borrow() {
                interrupted = true;
                break;
            }
            match self.member(&b, p, stop).await {
                Ok(()) => {
                    store::mark(self, &b.build_id, &p.project_id, S::Ready, None).await?;
                    if let Some(warm) = self.warm_indexes.get() {
                        warm(
                            p.project_id.clone(),
                            self.data
                                .join("missions")
                                .join(mid)
                                .join("worktrees")
                                .join(&p.project_id),
                        );
                    }
                }
                Err(E::HostInterrupted) => {
                    interrupted = true;
                    break;
                }
                Err(e) => {
                    let state = if matches!(e, E::WorktreeChanged) || p.status == S::Ready {
                        S::NeedsAttention
                    } else {
                        S::Failed
                    };
                    store::mark(self, &b.build_id, &p.project_id, state, Some(e)).await?;
                    tracing::warn!(event = "build_worktree_preparation_failed", mission_id = mid,
                        build_id = %b.build_id, project_id = %p.project_id, code = ?e);
                }
            }
        }
        store::aggregate(self, mid, interrupted).await
    }
    async fn member(&self, b: &BuildPreparation, p: &BuildWorktree, stop: &Stop) -> G<()> {
        let bid = b.build_id.clone();
        let pid = p.project_id.clone();
        let mut db = store::connect_sqlx(&self.data)
            .await
            .map_err(|_| E::GitFailed)?;
        let (loc_json, mut reservation): (String, Option<String>) = sqlx::query_as(
            "SELECT location,directory_id FROM build_members WHERE build_id=? AND project_id=?",
        )
        .bind(&bid)
        .bind(&pid)
        .fetch_one(&mut db)
        .await
        .map_err(|_| E::GitFailed)?;
        drop(db);
        let expected: git::Location =
            serde_json::from_str(&loc_json).map_err(|_| E::ProjectUnavailable)?;
        let root = tokio::select! {
            ()=git::stopped(stop.clone())=>return Err(E::HostInterrupted),
            location=(self.ports.project_location)(pid.clone())=>location.map_err(|_|E::ProjectUnavailable)?,
        };
        let loc = git::location(root, stop).await?;
        if loc != expected {
            return Err(E::ProjectUnavailable);
        }
        let parent = self
            .data
            .join("missions")
            .join(&b.mission_id)
            .join("worktrees");
        let tree = parent.join(&pid);
        let branch = format!("refs/heads/{}", p.branch);
        if p.status != S::Ready {
            store::mark(self, &bid, &pid, S::Creating, None)
                .await
                .map_err(|_| E::GitFailed)?
        }
        if self.fault("after_intent") {
            return Err(E::HostInterrupted);
        }
        if tree.starts_with(&loc.root)
            || tree.starts_with(&loc.common)
            || loc.root.starts_with(&tree)
        {
            return Err(E::PathTaken);
        }
        let par = Dir::walk(&parent, true)?;
        // A ready member can advance even if the Host was interrupted during an
        // audit. Keep the Build base pinned to the original commit.
        let mut observed = p.clone();
        if p.status == S::Ready {
            observed.base_commit = git::tip(&loc.root, &branch, stop).await?;
            if observed.base_commit != p.base_commit {
                git::run(
                    &loc.root,
                    &[
                        "merge-base",
                        "--is-ancestor",
                        &p.base_commit,
                        &observed.base_commit,
                    ],
                    stop,
                )
                .await?;
            }
        }
        if let Some(early) = self.early_stamp(&b.mission_id, p, &loc)? {
            if reservation.as_ref().is_some_and(|saved| saved != &early) {
                return Err(E::WorktreeChanged);
            }
            verify_identity(&loc, &tree, p, &early, stop).await?;
            let mut db = store::connect_sqlx(&self.data)
                .await
                .map_err(|_| E::GitFailed)?;
            let raw: String = sqlx::query_scalar(
                "SELECT payload FROM build_operations WHERE build_id=? AND kind='approve'",
            )
            .bind(&bid)
            .fetch_one(&mut db)
            .await
            .map_err(|_| E::GitFailed)?;
            drop(db);
            let accepted: super::approval::ReviewedBuild =
                serde_json::from_str(&raw).map_err(|_| E::WorktreeChanged)?;
            if p.status != S::Ready
                && let Some(commit) = accepted.specify_commits.get(&pid)
            {
                // Idempotent across death on either side of ref CAS. Never move the user's
                // base branch or change the working files. A foreign/staged edit fails closed.
                let approved = self
                    .documents(&b.mission_id, b.specification_revision)
                    .await?;
                let mut mine = approved.get(&pid).cloned().unwrap_or_default();
                if !mine.is_empty() {
                    // Establish the reviewed snapshot before the branch moves so the
                    // checkout, index and commit agree for exactly these paths. The
                    // live digest is re-checked here, not only at approval.
                    super::documents::current(&loc.root, &mine)?;
                    super::documents::materialize(&tree, &mine, stop).await?;
                    self.include_verification_check(
                        &b.mission_id,
                        b.specification_revision,
                        &pid,
                        &tree,
                        &early,
                        &mut mine,
                    )
                    .await?;
                }
                let expected = if mine.is_empty() {
                    super::early::snapshot(&self.data, &tree, &p.base_commit, stop).await?
                } else {
                    super::documents::commit(&self.data, &tree, &p.base_commit, &mine, stop).await?
                };
                let current = git::tip(&loc.root, &branch, stop).await?;
                if (current != p.base_commit && current != *commit)
                    || !git::oid(commit)
                    || expected != *commit
                {
                    return Err(E::WorktreeChanged);
                }
                let base_tree = git::text(
                    &tree,
                    &[
                        "rev-parse",
                        "--verify",
                        &format!("{}^{{tree}}", p.base_commit),
                    ],
                    stop,
                )
                .await?;
                let new_tree = git::text(
                    &tree,
                    &["rev-parse", "--verify", &format!("{commit}^{{tree}}")],
                    stop,
                )
                .await?;
                let staged = git::text(&tree, &["write-tree"], stop).await?;
                if staged != base_tree && staged != new_tree {
                    return Err(E::WorktreeChanged);
                }
                let mut registered = p.clone();
                registered.base_commit = current.clone();
                if !registration(&loc, &tree, &registered, stop).await?
                    || git::text(
                        &tree,
                        &[
                            "for-each-ref",
                            "--format=%(refname) %(objectname) %(symref)",
                            &branch,
                        ],
                        stop,
                    )
                    .await?
                        != format!("{branch} {current} ")
                {
                    return Err(E::WorktreeChanged);
                }
                if current != *commit {
                    git::run(
                        &tree,
                        &["update-ref", "--no-deref", &branch, commit, &p.base_commit],
                        stop,
                    )
                    .await?;
                }
                if staged != new_tree {
                    git::run(&tree, &["read-tree", commit], stop).await?;
                }
                observed.base_commit = commit.clone();
            }
            if reservation.is_none() {
                self.save_directory(&bid, &pid, &early).await?;
                reservation = Some(early);
            }
        }
        let registered = registration(&loc, &tree, &observed, stop).await?;
        match &reservation {
            None => {
                if registered || !git::missing_ref(&loc.root, &branch, stop).await? {
                    return Err(E::BranchTaken);
                }
                let dir = par.reserve(&pid)?;
                let stamp = dir.identity()?;
                self.save_directory(&bid, &pid, &stamp).await?;
                reservation = Some(stamp);
            }
            Some(stamp) => {
                if git::exact(&tree).is_err() || git::stamp(&tree)? != *stamp {
                    return Err(E::WorktreeChanged);
                }
            }
        }
        let stamp = reservation.ok_or(E::WorktreeChanged)?;
        if !registered {
            if p.path.is_some() {
                return Err(E::WorktreeChanged);
            }
            if !git::missing_ref(&loc.root, &branch, stop).await? {
                return Err(E::BranchTaken);
            }
            if fs::read_dir(&tree)
                .map_err(|_| E::PathTaken)?
                .next()
                .is_some()
            {
                return Err(E::PathTaken);
            }
            git::no_filters(&loc.root, stop).await?;
            let path = tree.to_str().ok_or(E::PathTaken)?;
            git::run(
                &loc.root,
                &[
                    "worktree",
                    "add",
                    "--no-track",
                    "-b",
                    &p.branch,
                    "--",
                    path,
                    &p.base_commit,
                ],
                stop,
            )
            .await?;
            if self.fault("after_git") {
                return Err(E::HostInterrupted);
            }
        }
        verify(&loc, &tree, &observed, &stamp, stop).await?;
        let path = tree.to_str().ok_or(E::PathTaken)?;
        let mut db = store::connect_sqlx(&self.data)
            .await
            .map_err(|_| E::GitFailed)?;
        sqlx::query("UPDATE build_members SET path=? WHERE build_id=? AND project_id=?")
            .bind(path)
            .bind(&bid)
            .bind(&pid)
            .execute(&mut db)
            .await
            .map_err(|_| E::GitFailed)?;
        drop(db);
        if self.fault("after_path") {
            return Err(E::HostInterrupted);
        }
        verify(&loc, &tree, &observed, &stamp, stop).await?;
        Ok(())
    }
    async fn save_directory(&self, build: &str, project: &str, stamp: &str) -> G<()> {
        let mut db = store::connect_sqlx(&self.data)
            .await
            .map_err(|_| E::GitFailed)?;
        let changed = sqlx::query(
            "UPDATE build_members SET directory_id=? WHERE build_id=? AND project_id=? AND directory_id IS NULL",
        )
        .bind(stamp)
        .bind(build)
        .bind(project)
        .execute(&mut db)
        .await
        .map_err(|_| E::GitFailed)?
        .rows_affected();
        if changed != 1 {
            return Err(E::GitFailed);
        }
        Ok(())
    }

    fn fault(&self, _point: &str) -> bool {
        #[cfg(test)]
        {
            let mut slot = self.inject.lock().expect("fault control lock");
            if *slot == Some(_point) {
                *slot = None;
                return true;
            }
        }
        false
    }
}
