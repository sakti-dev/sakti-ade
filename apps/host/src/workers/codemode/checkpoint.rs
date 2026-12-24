//! Only this Host operation can write Git metadata. Shell/file bindings may not.
//! The explicit completion gate snapshots a linked Worker checkout, never a Project
//! checkout, using a private index and a CAS on its exact Worker ref. The Mission
//! checkpoint reuses the same fences for a checked-out Mission worktree branch.
use super::{WorkerRun, live_sqlx};
use crate::{
    builds::{git, prepare},
    db,
};
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_protocol::{BuildWorktree, WorktreePreparationStatus};
use std::{
    fs,
    future::Future,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
use tokio::sync::watch;

const WORKTREE_ROW_SQL: &str =
    "SELECT p.root_path,p.common_dir,a.base_commit,a.branch,a.directory_id FROM lifecycle_worker_attempts a
     JOIN projects p USING(project_id) WHERE a.attempt_id=?1 AND a.project_id=?2 AND a.build_id=?3 AND a.path=?4";
type WorktreeRow = (PathBuf, PathBuf, String, String, String);

async fn fetch_worktree_row(
    conn: &mut SqliteConnection,
    build_id: &str,
    project_id: &str,
    attempt_id: &str,
    cwd: &Path,
) -> Result<WorktreeRow, String> {
    let (root, common, pin, branch, directory): (String, String, String, String, String) =
        sqlx::query_as(WORKTREE_ROW_SQL)
            .bind(attempt_id)
            .bind(project_id)
            .bind(build_id)
            .bind(cwd.to_str())
            .fetch_one(conn)
            .await
            .map_err(|_| BLOCK)?;
    Ok((
        PathBuf::from(root),
        PathBuf::from(common),
        pin,
        branch,
        directory,
    ))
}

const BLOCK: &str = "Cannot checkpoint the assigned Worker worktree";
fn identical(a: &Path, b: &Path) -> bool {
    matches!((a.symlink_metadata(),b.symlink_metadata()),(Ok(a),Ok(b)) if a.is_file() && b.is_file() && a.ino()==b.ino() && a.dev()==b.dev())
}
struct Locks {
    source: PathBuf,
    index: PathBuf,
    head: PathBuf,
    uncertain: bool,
}
impl Drop for Locks {
    fn drop(&mut self) {
        if self.uncertain {
            return;
        }
        for path in [&self.head, &self.index] {
            if identical(&self.source, path) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

async fn ordinary(cwd: &Path, admin: &Path, stop: &watch::Receiver<bool>) -> Result<(), String> {
    for name in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
        "BISECT_START",
        "MERGE_AUTOSTASH",
        "AUTO_MERGE",
    ] {
        match admin.join(name).symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => {
                return Err("Resolve the current Git operation before completing the slice".into());
            }
        }
    }
    let staged = git::run(
        cwd,
        &[
            "diff",
            "--cached",
            "--no-ext-diff",
            "--no-textconv",
            "--name-only",
            "-z",
            "HEAD",
            "--",
        ],
        stop,
    )
    .await
    .map_err(|_| BLOCK)?;
    let unresolved = git::run(cwd, &["ls-files", "-u", "-z"], stop)
        .await
        .map_err(|_| BLOCK)?;
    if !staged.is_empty() || !unresolved.is_empty() {
        return Err("Staged or conflicted index; not overwriting it".into());
    }
    Ok(())
}
async fn snapshot(
    cwd: &Path,
    index: &Path,
    parent: &str,
    stop: &watch::Receiver<bool>,
) -> Result<String, String> {
    git::indexed(cwd, &["read-tree", parent], stop, index)
        .await
        .map_err(|_| BLOCK)?;
    git::indexed(cwd, &["add", "-A", "--", "."], stop, index)
        .await
        .map_err(|_| BLOCK)?;
    let raw = git::indexed(
        cwd,
        &[
            "diff",
            "--cached",
            "--raw",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            parent,
            "--",
        ],
        stop,
        index,
    )
    .await
    .map_err(|_| BLOCK)?;
    let mut fields = raw.split(|b| *b == 0);
    for _ in 0..=1024 {
        let Some(meta) = fields.next() else {
            return Err(BLOCK.into());
        };
        if meta.is_empty() {
            if fields.next().is_some() {
                return Err(BLOCK.into());
            }
            let oid = git::indexed(cwd, &["write-tree"], stop, index)
                .await
                .map_err(|_| BLOCK)?;
            let oid = std::str::from_utf8(&oid).map_err(|_| BLOCK)?.trim();
            return git::oid(oid)
                .then(|| oid.to_owned())
                .ok_or_else(|| BLOCK.into());
        }
        let mut modes = meta.strip_prefix(b":").ok_or(BLOCK)?.split(|b| *b == b' ');
        for _ in 0..2 {
            if !matches!(modes.next(), Some(b"000000" | b"100644" | b"100755")) {
                return Err("Changed symlinks or nested repositories require review".into());
            }
        }
        let path = std::str::from_utf8(fields.next().ok_or(BLOCK)?).map_err(|_| BLOCK)?;
        if path.is_empty()
            || path.len() > 4096
            || path.chars().any(char::is_control)
            || !Path::new(path)
                .components()
                .all(|c| matches!(c,std::path::Component::Normal(p) if p!=".git"))
        {
            return Err(BLOCK.into());
        }
    }
    Err("Worker change set is too large".into())
}

pub(super) async fn seal(
    r: &WorkerRun,
    stamp: &str,
    stop: &watch::Receiver<bool>,
) -> Result<(), String> {
    if *stop.borrow() || stop.has_changed().is_err() {
        return Err(BLOCK.into());
    }
    let row = {
        let mut c = db::connect_sqlite(&r.data_root.join("host.sqlite3"), db::Policy::Worker)
            .await
            .map_err(|_| BLOCK)?;
        let mut tx = c.begin().await.map_err(|_| BLOCK)?;
        if !live_sqlx(&mut tx, r).await.unwrap_or(false) {
            return Err(BLOCK.into());
        }
        let row = fetch_worktree_row(
            &mut tx,
            &r.build.build_id,
            &r.attempt.project_id,
            &r.attempt.attempt_id,
            &r.cwd,
        )
        .await?;
        let _ = tx.commit().await;
        row
    };
    let revalidate = || async {
        let Ok(mut c) =
            db::connect_sqlite(&r.data_root.join("host.sqlite3"), db::Policy::Worker).await
        else {
            return false;
        };
        let Ok(mut tx) = c.begin().await else {
            return false;
        };
        let ok = live_sqlx(&mut tx, r).await.unwrap_or(false);
        let _ = tx.commit().await;
        ok
    };
    let expected_branch = format!("sakti/w/{}/{}", r.build.mission_id, r.attempt.attempt_id);
    let _ = seal_worktree_git(
        &r.attempt.project_id,
        &expected_branch,
        &r.cwd,
        stamp,
        "Checkpoint assigned Worker slice",
        row,
        revalidate,
        stop,
    )
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn seal_worktree(
    data_root: &Path,
    mission_id: &str,
    build_id: &str,
    project_id: &str,
    attempt_id: &str,
    cwd: &Path,
    stamp: &str,
    commit_message: &str,
    still_valid: impl AsyncFn(&mut SqliteConnection) -> bool,
    stop: &watch::Receiver<bool>,
) -> Result<String, String> {
    if *stop.borrow() || stop.has_changed().is_err() {
        return Err(BLOCK.into());
    }
    let row = {
        let mut conn = db::connect_sqlite(&data_root.join("host.sqlite3"), db::Policy::Worker)
            .await
            .map_err(|_| BLOCK)?;
        if !still_valid(&mut conn).await {
            return Err(BLOCK.into());
        }
        fetch_worktree_row(&mut conn, build_id, project_id, attempt_id, cwd).await?
    };
    let revalidate = || async {
        let Ok(mut conn) =
            db::connect_sqlite(&data_root.join("host.sqlite3"), db::Policy::Worker).await
        else {
            return false;
        };
        still_valid(&mut conn).await
    };
    let expected_branch = format!("sakti/w/{mission_id}/{attempt_id}");
    seal_worktree_git(
        project_id,
        &expected_branch,
        cwd,
        stamp,
        commit_message,
        row,
        revalidate,
        stop,
    )
    .await
}

/// Commits the checked-out Mission worktree branch, or returns its existing clean
/// head. The authority row is the authorized ready `build_members` slot, so the
/// path, branch, base, common dir and directory stamp must all be the Host's own.
pub(super) async fn seal_mission_worktree(
    run: &WorkerRun,
    project_id: &str,
    cwd: &Path,
    stamp: &str,
    stop: &watch::Receiver<bool>,
) -> Result<String, String> {
    let data_root = &run.data_root;
    let mission_id = &run.build.mission_id;
    let build_id = &run.build.build_id;
    if *stop.borrow() || stop.has_changed().is_err() {
        return Err(BLOCK.into());
    }
    let component = |value: &str| {
        let mut parts = Path::new(value).components();
        !value.is_empty()
            && value.len() <= 128
            && !value.chars().any(char::is_control)
            && matches!(parts.next(), Some(std::path::Component::Normal(_)))
            && parts.next().is_none()
    };
    if !component(mission_id) || !component(project_id) {
        return Err(BLOCK.into());
    }
    const MISSION_ROW_SQL: &str =
        "SELECT m.path,m.location,m.base_commit,m.branch,m.directory_id FROM build_members m
         JOIN build_authorizations a USING(build_id)
         WHERE m.build_id=?1 AND a.mission_id=?2 AND m.project_id=?3 AND m.path=?4
           AND a.state='ready' AND m.state='ready'";
    let tree = data_root
        .join("missions")
        .join(mission_id)
        .join("worktrees")
        .join(project_id);
    if cwd != tree {
        return Err(BLOCK.into());
    }
    let row = {
        let mut conn = db::connect_sqlite(&data_root.join("host.sqlite3"), db::Policy::Delivery)
            .await
            .map_err(|_| BLOCK)?;
        if !live_sqlx(&mut conn, run).await.unwrap_or(false) {
            return Err(BLOCK.into());
        }
        let (path, location, base, branch, directory): (String, String, String, String, String) =
            sqlx::query_as(MISSION_ROW_SQL)
                .bind(build_id)
                .bind(mission_id)
                .bind(project_id)
                .bind(cwd.to_str())
                .fetch_one(&mut conn)
                .await
                .map_err(|_| BLOCK)?;
        if Path::new(&path) != tree {
            return Err(BLOCK.into());
        }
        let location: git::Location = serde_json::from_str(&location).map_err(|_| BLOCK)?;
        (location.root, location.common, base, branch, directory)
    };
    let revalidate = || async {
        let Ok(mut conn) =
            db::connect_sqlite(&data_root.join("host.sqlite3"), db::Policy::Delivery).await
        else {
            return false;
        };
        live_sqlx(&mut conn, run).await.unwrap_or(false)
    };
    let expected_branch = format!("sakti/m/{mission_id}/{project_id}");
    seal_worktree_git(
        project_id,
        &expected_branch,
        cwd,
        stamp,
        "Checkpoint Mission worktree",
        row,
        revalidate,
        stop,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn seal_worktree_git<Fut: Future<Output = bool>>(
    project_id: &str,
    expected_branch: &str,
    cwd: &Path,
    stamp: &str,
    commit_message: &str,
    (root, common, pin, branch, directory): WorktreeRow,
    revalidate: impl FnOnce() -> Fut,
    stop: &watch::Receiver<bool>,
) -> Result<String, String> {
    if !git::oid(&pin) || directory != stamp || branch != expected_branch {
        return Err(BLOCK.into());
    }
    let reference = format!("refs/heads/{branch}");
    let loc = git::location(root.clone(), stop).await.map_err(|_| BLOCK)?;
    if loc.common != common || root == cwd {
        return Err(BLOCK.into());
    }
    let parent = git::tip(&root, &reference, stop).await.map_err(|_| BLOCK)?;
    git::run(&root, &["merge-base", "--is-ancestor", &pin, &parent], stop)
        .await
        .map_err(|_| BLOCK)?;
    let tree = BuildWorktree {
        project_id: project_id.to_owned(),
        base_branch: String::new(),
        base_commit: parent.clone(),
        branch,
        path: cwd.to_str().map(str::to_owned),
        status: WorktreePreparationStatus::Ready,
        error_code: None,
    };
    prepare::verify_identity(&loc, cwd, &tree, stamp, stop)
        .await
        .map_err(|_| BLOCK)?;
    if !prepare::registration(&loc, cwd, &tree, stop)
        .await
        .map_err(|_| BLOCK)?
    {
        return Err(BLOCK.into());
    }
    let admin = PathBuf::from(
        git::text(cwd, &["rev-parse", "--absolute-git-dir"], stop)
            .await
            .map_err(|_| BLOCK)?,
    );
    if admin.parent() != Some(common.join("worktrees").as_path()) || git::exact(&admin).is_err() {
        return Err(BLOCK.into());
    }
    git::no_filters(cwd, stop).await.map_err(|_| BLOCK)?;
    ordinary(cwd, &admin, stop).await?;
    let temp = tempfile::TempDir::new_in(&admin).map_err(|_| BLOCK)?;
    let index = temp.path().join("candidate");
    let tree_id = snapshot(cwd, &index, &parent, stop).await?;
    let base_tree = git::text(cwd, &["rev-parse", &format!("{parent}^{{tree}}")], stop)
        .await
        .map_err(|_| BLOCK)?;
    if base_tree == tree_id {
        return Ok(parent);
    }
    let target = git::indexed(
        cwd,
        &[
            "-c",
            "commit.gpgSign=false",
            "commit-tree",
            &tree_id,
            "-p",
            &parent,
            "-m",
            commit_message,
        ],
        stop,
        &index,
    )
    .await
    .map_err(|_| BLOCK)?;
    let target = std::str::from_utf8(&target).map_err(|_| BLOCK)?.trim();
    if !git::oid(target) {
        return Err(BLOCK.into());
    }
    let mut lock = Locks {
        source: index.clone(),
        head: admin.join("HEAD.lock"),
        index: admin.join("index.lock"),
        uncertain: false,
    };
    fs::hard_link(&index, &lock.index).map_err(|_| "Git index is busy")?;
    fs::hard_link(&index, &lock.head).map_err(|_| "Git HEAD is busy")?;
    ordinary(cwd, &admin, stop).await?;
    prepare::verify_identity(&loc, cwd, &tree, stamp, stop)
        .await
        .map_err(|_| BLOCK)?;
    if snapshot(cwd, &temp.path().join("verify"), &parent, stop).await? != tree_id {
        return Err("Worker changed while checkpointing".into());
    }
    if !revalidate().await || *stop.borrow() {
        return Err(BLOCK.into());
    }
    // Hold the worktree's HEAD and index locks through publication. The main
    // checkout is used only to address the exact ref; no checkout files are touched.
    lock.uncertain = true;
    let changed = git::run(
        &root,
        &["update-ref", "--no-deref", &reference, target, &parent],
        stop,
    )
    .await;
    if changed.is_err() {
        // Unknown disposition keeps both locks rather than publishing/dropping
        // a potentially stale index. An operator inspects the exact Worker ref.
        let (_tx, probe) = watch::channel(false);
        if git::tip(&root, &reference, &probe).await.ok().as_ref() == Some(&parent) {
            lock.uncertain = false;
        }
        return Err("Worker ref changed or update was interrupted".into());
    }
    if !identical(&index, &lock.head) || !identical(&index, &lock.index) {
        return Err(BLOCK.into());
    }
    fs::rename(&lock.index, admin.join("index")).map_err(|_| BLOCK)?;
    lock.uncertain = false;
    Ok(target.to_owned())
}
