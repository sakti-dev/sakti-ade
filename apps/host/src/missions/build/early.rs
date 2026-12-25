//! A Specify reservation is Host-owned proof outside the writable checkout.
//! No checked-out directory or branch is ever adopted merely because it exists.
use super::{
    Builds,
    directory::Dir,
    documents,
    git::{self, G, Stop},
    prepare,
};
use sakti_protocol::{
    BuildPreparationError as E, BuildWorktree, Mission, WorktreePreparationStatus,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

/// Read-only identity of the Mission-owned Specify worktree of a
/// single-Project Mission, for a caller that reads a reviewed file from it.
/// Nothing supplied by a model selects a directory: the stored reservation
/// must bind the Mission, Project, branch, pinned base, registered Project
/// location and directory stamp, and the live worktree must still carry that
/// branch and HEAD, before the caller opens anything. Returns the worktree path
/// and the directory stamp to pin the opened handle against.
pub(crate) async fn verification_worktree(
    root: &Path,
    mission: &Mission,
    location: &git::Location,
    stop: &Stop,
) -> G<(PathBuf, String)> {
    let [project] = mission.projects.as_slice() else {
        return Err(E::WorktreeChanged);
    };
    let mid = &mission.mission_id;
    if super::id(mid).ok().as_ref() != Some(mid)
        || super::id(&project.project_id).ok().as_ref() != Some(&project.project_id)
        || !git::branch(&project.base_branch)
        || !git::oid(&project.base_commit)
    {
        return Err(E::WorktreeChanged);
    }
    let worktree = BuildWorktree {
        project_id: project.project_id.clone(),
        base_branch: project.base_branch.clone(),
        base_commit: project.base_commit.clone(),
        branch: format!("sakti/m/{mid}/{}", project.project_id),
        path: None,
        status: WorktreePreparationStatus::Pending,
        error_code: None,
    };
    let receipts = root.join("missions").join(mid).join("specify-reservations");
    Dir::walk(&receipts, false)?;
    let reservation = read(&receipts, &project.project_id)?.ok_or(E::WorktreeChanged)?;
    bind(&reservation, mid, &worktree, location)?;
    let tree = root
        .join("missions")
        .join(mid)
        .join("worktrees")
        .join(&project.project_id);
    prepare::verify_identity(location, &tree, &worktree, &reservation.directory, stop).await?;
    if !prepare::registration(location, &tree, &worktree, stop).await? {
        return Err(E::WorktreeChanged);
    }
    Ok((tree, reservation.directory))
}

#[derive(Serialize, Deserialize)]
struct Reservation {
    mission: String,
    project: String,
    branch: String,
    base: String,
    directory: String,
    location: git::Location,
}
fn read(dir: &Path, id: &str) -> G<Option<Reservation>> {
    let directory = Dir::walk(dir, false)?;
    let path = directory.at(id);
    let f = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(E::WorktreeChanged),
    };
    let m = f.metadata().map_err(|_| E::WorktreeChanged)?;
    if !m.is_file()
        || m.nlink() != 1
        || m.len() > 16384
        || m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o077 != 0
    {
        return Err(E::WorktreeChanged);
    }
    let mut bytes = Vec::new();
    f.take(16385)
        .read_to_end(&mut bytes)
        .map_err(|_| E::WorktreeChanged)?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| E::WorktreeChanged)
}
fn save(dir: &Path, r: &Reservation) -> G<()> {
    let directory = Dir::walk(dir, false)?;
    let dir = directory.at(".");
    let mut f = tempfile::NamedTempFile::new_in(&dir).map_err(|_| E::GitFailed)?;
    f.write_all(&serde_json::to_vec(r).map_err(|_| E::GitFailed)?)
        .map_err(|_| E::GitFailed)?;
    f.as_file().sync_all().map_err(|_| E::GitFailed)?;
    f.persist_noclobber(dir.join(&r.project))
        .map_err(|_| E::PathTaken)?;
    fs::File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|_| E::GitFailed)
}
fn bind(r: &Reservation, mid: &str, t: &BuildWorktree, loc: &git::Location) -> G<()> {
    if r.mission == mid
        && r.project == t.project_id
        && r.branch == t.branch
        && r.base == t.base_commit
        && &r.location == loc
    {
        Ok(())
    } else {
        Err(E::WorktreeChanged)
    }
}
impl Builds {
    fn receipt_dir(&self, mid: &str) -> PathBuf {
        self.data
            .join("missions")
            .join(mid)
            .join("specify-reservations")
    }
    pub(super) fn received_early(&self, mid: &str, pid: &str) -> bool {
        self.receipt_dir(mid).join(pid).symlink_metadata().is_ok()
    }
    pub(super) fn early_stamp(
        &self,
        mid: &str,
        p: &BuildWorktree,
        loc: &git::Location,
    ) -> G<Option<String>> {
        let dir = self.receipt_dir(mid);
        if dir
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Ok(None);
        }
        Dir::walk(&dir, false)?;
        let Some(r) = read(&dir, &p.project_id)? else {
            return Ok(None);
        };
        bind(&r, mid, p, loc)?;
        Ok(Some(r.directory))
    }

    /// Called before the approval-origin turn; idempotent for repeat submissions and restart.
    pub(crate) async fn ensure_mission_worktrees(
        &self,
        m: &Mission,
        stop: &Stop,
    ) -> G<Vec<PathBuf>> {
        let _guard = self.merge_lock(&m.mission_id).lock_owned().await;
        let mid = &m.mission_id;
        if super::id(mid).ok().as_ref() != Some(mid)
            || !(1..=8).contains(&m.projects.len())
            || self
                .current(mid.clone())
                .await
                .map_err(|_| E::GitFailed)?
                .is_some()
        {
            return Err(E::WorktreeChanged);
        }
        let parent = self.data.join("missions").join(mid).join("worktrees");
        let owned = Dir::walk(&parent, true)?;
        let receipts = self.receipt_dir(mid);
        Dir::walk(&receipts, true)?;
        let mut plans = Vec::new();
        let mut seen = BTreeSet::new();
        for p in &m.projects {
            if super::id(&p.project_id).ok().as_ref() != Some(&p.project_id)
                || !git::branch(&p.base_branch)
                || !git::oid(&p.base_commit)
            {
                return Err(E::ProjectUnavailable);
            }
            let loc = git::location(
                (self.ports.project_location)(p.project_id.clone())
                    .await
                    .map_err(|_| E::ProjectUnavailable)?,
                stop,
            )
            .await?;
            let tree = parent.join(&p.project_id);
            if [loc.common.as_path(), loc.root.as_path()]
                .iter()
                .any(|r| tree.starts_with(r) || r.starts_with(&tree))
                || !seen.insert(loc.common.clone())
            {
                return Err(E::PathTaken);
            }
            let target = BuildWorktree {
                project_id: p.project_id.clone(),
                base_branch: p.base_branch.clone(),
                base_commit: p.base_commit.clone(),
                branch: format!("sakti/m/{mid}/{}", p.project_id),
                path: None,
                status: WorktreePreparationStatus::Pending,
                error_code: None,
            };
            plans.push((tree, loc, target));
        }
        let mut paths = Vec::new();
        for (tree, loc, p) in plans {
            let reference = format!("refs/heads/{}", p.branch);
            let registered = prepare::registration(&loc, &tree, &p, stop).await?;
            let stamp = if let Some(r) = read(&receipts, &p.project_id)? {
                bind(&r, mid, &p, &loc)?;
                r.directory
            } else {
                if registered || !git::missing_ref(&loc.root, &reference, stop).await? {
                    return Err(E::BranchTaken);
                }
                // Leave an unreceipted crash window blocked, never adopt a foreign empty directory.
                let stamp = owned.reserve(&p.project_id)?.identity()?;
                save(
                    &receipts,
                    &Reservation {
                        mission: mid.clone(),
                        project: p.project_id.clone(),
                        branch: p.branch.clone(),
                        base: p.base_commit.clone(),
                        location: loc.clone(),
                        directory: stamp.clone(),
                    },
                )?;
                stamp
            };
            if git::stamp(&tree)? != stamp {
                return Err(E::WorktreeChanged);
            }
            if !registered {
                if !git::missing_ref(&loc.root, &reference, stop).await?
                    || fs::read_dir(&tree)
                        .map_err(|_| E::PathTaken)?
                        .next()
                        .is_some()
                {
                    return Err(E::PathTaken);
                }
                git::no_filters(&loc.root, stop).await?;
                git::run(
                    &loc.root,
                    &[
                        "worktree",
                        "add",
                        "--no-track",
                        "-b",
                        &p.branch,
                        "--",
                        tree.to_str().ok_or(E::PathTaken)?,
                        &p.base_commit,
                    ],
                    stop,
                )
                .await?;
            }
            prepare::verify_identity(&loc, &tree, &p, &stamp, stop).await?;
            if !prepare::registration(&loc, &tree, &p, stop).await? {
                return Err(E::WorktreeChanged);
            }
            paths.push(tree)
        }
        Ok(paths)
    }

    /// Reviewed Project documents for one approved revision, keyed by Project.
    pub(super) async fn documents(&self, mission: &str, revision: u32) -> G<documents::Projects> {
        let mut db = super::store::connect_sqlx(&self.data)
            .await
            .map_err(|_| E::GitFailed)?;
        documents::approved(&mut db, mission, revision)
            .await
            .map_err(|_| E::GitFailed)
    }

    pub(super) async fn include_verification_check(
        &self,
        mission: &str,
        revision: u32,
        project: &str,
        tree: &Path,
        stamp: &str,
        documents: &mut Vec<documents::Document>,
    ) -> G<()> {
        if documents.is_empty() {
            return Ok(());
        }
        let mut db = super::store::connect_sqlx(&self.data)
            .await
            .map_err(|_| E::GitFailed)?;
        documents::include_verification_check(
            &mut db, mission, revision, project, tree, stamp, documents,
        )
        .await
    }

    /// The approved revision whose documents Build may commit, when one exists.
    pub(super) async fn approved_revision(&self, mission: &str) -> G<Option<u32>> {
        let mut db = super::store::connect_sqlx(&self.data)
            .await
            .map_err(|_| E::GitFailed)?;
        let revision: Option<Option<u32>> = reylo::sqlx::query_scalar::<_, Option<u32>>(
            "SELECT approved_revision FROM mission_delivery_gate WHERE mission_id=?",
        )
        .bind(mission)
        .fetch_optional(&mut db)
        .await
        .map_err(|_| E::GitFailed)?;
        Ok(revision.flatten())
    }

    pub(super) async fn reviewed_changes(
        &self,
        m: &Mission,
        reviewed_revision: Option<u32>,
        stop: &Stop,
    ) -> G<(BTreeMap<String, String>, Vec<Value>)> {
        let mut pins = BTreeMap::new();
        let mut changes = Vec::new();
        if super::id(&m.mission_id).ok().as_ref() != Some(&m.mission_id) {
            return Err(E::WorktreeChanged);
        }
        let revision = match reviewed_revision {
            Some(revision) => Some(revision),
            None => self.approved_revision(&m.mission_id).await?,
        };
        let approved = match revision {
            Some(revision) => self.documents(&m.mission_id, revision).await?,
            None => documents::Projects::new(),
        };
        // A reviewed document that changed after the Leader proposed it is a
        // different specification. Check it before any pin exists, so approval
        // can never pin content the user did not review.
        for p in &m.projects {
            if super::id(&p.project_id).ok().as_ref() != Some(&p.project_id) {
                return Err(E::WorktreeChanged);
            }
            if let Some(mine) = approved.get(&p.project_id) {
                documents::current(
                    &(self.ports.project_location)(p.project_id.clone())
                        .await
                        .map_err(|_| E::ProjectUnavailable)?,
                    mine,
                )?;
            }
        }
        let dir = self.receipt_dir(&m.mission_id);
        if dir
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Ok((pins, changes));
        }
        Dir::walk(&dir, false)?;
        for p in &m.projects {
            let Some(r) = read(&dir, &p.project_id)? else {
                continue;
            };
            let tree = self
                .data
                .join("missions")
                .join(&m.mission_id)
                .join("worktrees")
                .join(&p.project_id);
            let t = BuildWorktree {
                project_id: p.project_id.clone(),
                base_branch: p.base_branch.clone(),
                base_commit: p.base_commit.clone(),
                branch: format!("sakti/m/{}/{}", m.mission_id, p.project_id),
                path: None,
                status: WorktreePreparationStatus::Pending,
                error_code: None,
            };
            let loc = git::location(
                (self.ports.project_location)(p.project_id.clone())
                    .await
                    .map_err(|_| E::ProjectUnavailable)?,
                stop,
            )
            .await?;
            bind(&r, &m.mission_id, &t, &loc)?;
            prepare::verify_identity(&loc, &tree, &t, &r.directory, stop).await?;
            if !prepare::registration(&loc, &tree, &t, stop).await? {
                return Err(E::WorktreeChanged);
            }
            let mut mine = approved.get(&p.project_id).cloned().unwrap_or_default();
            if let Some(revision) = revision {
                self.include_verification_check(
                    &m.mission_id,
                    revision,
                    &p.project_id,
                    &tree,
                    &r.directory,
                    &mut mine,
                )
                .await?;
            }
            // Only the reviewed snapshot may advance a Mission branch when the
            // approval pinned Project documents; the legacy whole-worktree
            // snapshot stays for a revision that has no Project source.
            let commit = if mine.is_empty() {
                snapshot(&self.data, &tree, &t.base_commit, stop).await?
            } else {
                documents::commit(&self.data, &tree, &t.base_commit, &mine, stop).await?
            };
            if commit != t.base_commit {
                let diff = git::run(
                    &tree,
                    &[
                        "diff",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--binary",
                        &t.base_commit,
                        &commit,
                        "--",
                    ],
                    stop,
                )
                .await?;
                changes.push(json!({"project_id":p.project_id,"base_commit":t.base_commit,"commit":commit,"diff":std::str::from_utf8(&diff).map_err(|_|E::GitFailed)?}));
                pins.insert(p.project_id.clone(), commit);
            }
        }
        Ok((pins, changes))
    }
}
fn oid(raw: Vec<u8>) -> G<String> {
    let s = std::str::from_utf8(&raw)
        .map_err(|_| E::GitFailed)?
        .strip_suffix('\n')
        .ok_or(E::GitFailed)?;
    if git::oid(s) {
        Ok(s.to_owned())
    } else {
        Err(E::GitFailed)
    }
}

pub(crate) async fn confirm_verification_worktree(
    root: &Path,
    mission: &Mission,
    location: &git::Location,
    check: &sakti_protocol::VerificationCheck,
    digest: &str,
    stop: &Stop,
) -> Result<(), &'static str> {
    let (path, stamp) = verification_worktree(root, mission, location, stop)
        .await
        .map_err(|_| git::CHECK_SNAPSHOT_STALE)?;
    git::confirm_worktree_check(&path, &stamp, check, digest)?;
    let confirmed = verification_worktree(root, mission, location, stop)
        .await
        .map_err(|_| git::CHECK_SNAPSHOT_STALE)?;
    if confirmed != (path, stamp) {
        return Err(git::CHECK_SNAPSHOT_STALE);
    }
    Ok(())
}
/// Materialize the reviewed content in an alternate index. The real worktree, index and
/// refs stay untouched until a human explicitly echoes the exact candidate commit.
pub(super) async fn snapshot(data: &Path, tree: &Path, base: &str, stop: &Stop) -> G<String> {
    git::no_filters(tree, stop).await?;
    let tmp = tempfile::Builder::new()
        .prefix("review-index-")
        .tempdir_in(data)
        .map_err(|_| E::GitFailed)?;
    let idx = tmp.path().join("index");
    git::indexed(tree, &["read-tree", base], stop, &idx).await?;
    git::indexed(tree, &["add", "-A", "--", "."], stop, &idx).await?;
    let tree_oid = oid(git::indexed(tree, &["write-tree"], stop, &idx).await?)?;
    if git::text(
        tree,
        &["rev-parse", "--verify", &format!("{base}^{{tree}}")],
        stop,
    )
    .await?
        == tree_oid
    {
        return Ok(base.into());
    }
    oid(git::indexed(
        tree,
        &[
            "-c",
            "commit.gpgSign=false",
            "commit-tree",
            &tree_oid,
            "-p",
            base,
            "-m",
            "Approved Specify worktree",
        ],
        stop,
        &idx,
    )
    .await?)
}

impl Builds {
    /// Resolve mounts only from a positively identified checkout; missing members on a
    /// failed Build get no mount (the recovery binding itself needs none).
    pub(crate) async fn leader_mounts(
        &self,
        m: &Mission,
        stop: &Stop,
    ) -> G<Vec<(String, PathBuf, String)>> {
        let mut mounts = Vec::new();
        if let Some(b) = self
            .current(m.mission_id.clone())
            .await
            .map_err(|_| E::GitFailed)?
        {
            let _guard = self.merge_lock(&m.mission_id).lock_owned().await;
            for p in &b.projects {
                let Some(path) = p.path.as_ref().map(PathBuf::from) else {
                    continue;
                };
                let expected = self
                    .data
                    .join("missions")
                    .join(&m.mission_id)
                    .join("worktrees")
                    .join(&p.project_id);
                if expected != path {
                    return Err(E::WorktreeChanged);
                }
                let (bid, pid) = (b.build_id.clone(), p.project_id.clone());
                let mut db = super::store::connect_sqlx(&self.data)
                    .await
                    .map_err(|_| E::WorktreeChanged)?;
                let (raw, stamp): (String, String) = reylo::sqlx::query_as(
                    "SELECT location,directory_id FROM build_members WHERE build_id=? AND project_id=?",
                ).bind(bid).bind(pid).fetch_one(&mut db).await.map_err(|_| E::WorktreeChanged)?;
                drop(db);
                let loc: git::Location =
                    serde_json::from_str(&raw).map_err(|_| E::WorktreeChanged)?;
                let actual = git::location(
                    (self.ports.project_location)(p.project_id.clone())
                        .await
                        .map_err(|_| E::ProjectUnavailable)?,
                    stop,
                )
                .await?;
                if loc != actual {
                    return Err(E::WorktreeChanged);
                }
                prepare::verify_identity(&loc, &path, p, &stamp, stop).await?;
                mounts.push((p.project_id.clone(), path, stamp))
            }
        } else {
            for (p, t) in m
                .projects
                .iter()
                .zip(self.ensure_mission_worktrees(m, stop).await?)
            {
                let stamp = git::stamp(&t)?;
                mounts.push((p.project_id.clone(), t, stamp))
            }
        }
        Ok(mounts)
    }
}
