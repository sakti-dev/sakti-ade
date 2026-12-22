//! Onboarding is the only caller that may write these reviewed setup files.
use crate::projects::git::{GitCheckout, command, run};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use super::{Error, Result};

pub(super) const AGENTS: &str = "AGENTS.md";
pub(super) const CONFIG: &str = ".agents/sakti.json";
const CAP: usize = 1024 * 1024;

fn git_command(root: &Path) -> Result<Command> {
    let mut cmd = command().map_err(|_| Error::Git)?;
    // Worktree creation and fast-forward merge invoke Git child commands.
    let executable_dir = Path::new(cmd.get_program())
        .parent()
        .ok_or(Error::Git)?
        .to_owned();
    cmd.env("PATH", executable_dir)
        .args([
            "-c",
            "submodule.recurse=false",
            "-c",
            "gc.auto=0",
            "-c",
            "core.attributesFile=/dev/null",
        ])
        .arg("-C")
        .arg(root)
        .arg("--literal-pathspecs");
    Ok(cmd)
}

fn execute(cmd: &mut Command) -> Result<Vec<u8>> {
    run(
        cmd,
        &[],
        CAP,
        false,
        Instant::now() + Duration::from_secs(15),
    )
    .map_err(|_| Error::Git)
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    execute(git_command(root)?.args(args))
}

fn no_external_filters(root: &Path) -> Result<()> {
    let config = git(root, &["config", "--name-only", "--list"])?;
    if config.split(|byte| *byte == b'\n').any(|key| {
        key.starts_with(b"filter.")
            || key == b"core.alternaterefscommand"
            || key == b"extensions.partialclone"
            || key.starts_with(b"remote.") && key.ends_with(b".promisor")
    }) {
        return Err(Error::Conflict);
    }
    Ok(())
}

fn commit_command(root: &Path) -> Result<Command> {
    let mut commit = git_command(root)?;
    for who in ["AUTHOR", "COMMITTER"] {
        let mut identity = git_command(root)?;
        identity.env_remove("GIT_CONFIG_GLOBAL");
        for key in ["HOME", "XDG_CONFIG_HOME"] {
            if let Some(value) = env::var_os(key) {
                identity.env(key, value);
            }
        }
        let output = execute(identity.args(["var", &format!("GIT_{who}_IDENT")]))?;
        let output = std::str::from_utf8(&output).map_err(|_| Error::Git)?;
        let (name, remainder) = output.rsplit_once(" <").ok_or(Error::Git)?;
        let (email, _) = remainder.split_once("> ").ok_or(Error::Git)?;
        commit.env(format!("GIT_{who}_NAME"), name);
        commit.env(format!("GIT_{who}_EMAIL"), email);
    }
    commit.args(["-c", "commit.gpgsign=false"]);
    Ok(commit)
}

pub(super) fn branch(repo: &GitCheckout) -> Result<String> {
    let output = git(&repo.root, &["symbolic-ref", "HEAD"])?;
    let branch = std::str::from_utf8(&output)
        .map_err(|_| Error::Git)?
        .trim_end();
    if !branch.starts_with("refs/heads/") {
        return Err(Error::Git);
    }
    Ok(branch.to_owned())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Changes {
    pub token: String,
    pub entries: Vec<String>,
    pub can_commit: bool,
}

pub(super) fn changes(repo: &GitCheckout) -> Result<Changes> {
    let root = &repo.root;
    no_external_filters(root)?;
    let status = git(
        root,
        &[
            "status",
            "--porcelain=v1",
            "--no-renames",
            "--untracked-files=all",
            "-z",
        ],
    )?;
    let mut hash = Sha256::new();
    hash.update(repo.commit.as_bytes());
    hash.update(branch(repo)?.as_bytes());
    hash.update(&status);
    hash.update(git(root, &["diff", "--cached", "--raw", "-z"])?);
    let mut entries = Vec::new();
    let mut can_commit = true;
    let mut seen = std::collections::BTreeSet::new();
    for item in status
        .split(|byte| *byte == 0)
        .filter(|item| !item.is_empty())
    {
        let entry = std::str::from_utf8(item).map_err(|_| Error::Git)?;
        let path = entry.get(3..).ok_or(Error::Git)?;
        if entries.len() == 512 {
            return Err(Error::Git);
        }
        // Do not silently discard a staged version different from both HEAD
        // and disk; preserve it for the user to resolve explicitly.
        if !seen.insert(path) || item[0] != b' ' && item[1] != b' ' && &item[..2] != b"??" {
            can_commit = false;
        }
        entries.push(entry.to_owned());
        let path = root.join(path);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() => match read(&path, CAP) {
                Ok(Some(bytes)) => {
                    hash.update((bytes.len() as u64).to_le_bytes());
                    hash.update(bytes);
                }
                _ => can_commit = false,
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => hash.update(b"missing"),
            _ => can_commit = false,
        }
        if matches!(
            &item[..2],
            b"DD" | b"AU" | b"UD" | b"UA" | b"DU" | b"AA" | b"UU"
        ) {
            can_commit = false;
        }
    }
    Ok(Changes {
        token: format!("{:x}", hash.finalize()),
        entries,
        can_commit,
    })
}

fn safe_path(root: &Path, relative: &str) -> Result<PathBuf> {
    let path = root.join(relative);
    let parent = path.parent().ok_or(Error::Conflict)?;
    if parent != root {
        match fs::symlink_metadata(parent) {
            Ok(meta) if meta.is_dir() && !meta.is_symlink() => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(Error::Conflict),
        }
    }
    Ok(path)
}

fn read(path: &Path, limit: usize) -> std::io::Result<Option<Vec<u8>>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    let mut bytes = Vec::new();
    file.take((limit + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(std::io::Error::other("file too large"));
    }
    Ok(Some(bytes))
}

pub(super) fn existing_setup(root: &Path) -> Result<(bool, bool)> {
    let exists = |path| -> Result<bool> {
        let path = safe_path(root, path)?;
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() => Ok(true),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
            _ => Err(Error::Conflict),
        }
    };
    Ok((
        exists(AGENTS)?,
        exists(CONFIG)? || exists(".agents/scripts.json")?,
    ))
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(super) struct WorktreeDiff {
    pub changed_files: Vec<String>,
    pub has_changes: bool,
    pub snapshot: Value,
    // Full Git tree identity, including bytes outside preview budgets and file modes.
    pub tree_oid: String,
}

fn checkout_at(path: &Path) -> Result<GitCheckout> {
    crate::projects::git::checkout(path).map_err(|_| Error::Conflict)
}

fn oid(bytes: Vec<u8>) -> Result<String> {
    let id = std::str::from_utf8(&bytes)
        .map_err(|_| Error::Git)?
        .trim_end();
    if !matches!(id.len(), 40 | 64) || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::Git);
    }
    Ok(id.to_owned())
}

pub(super) fn identify(repo: &GitCheckout, path: &Path) -> Result<GitCheckout> {
    let tree = checkout_at(path)?;
    let actual = git(path, &["rev-parse", "--path-format=absolute", "--git-dir"])?;
    let admin = Path::new(
        std::str::from_utf8(&actual)
            .map_err(|_| Error::Git)?
            .trim_end(),
    );
    if tree.root != path
        || tree.root == repo.root
        || tree.common_dir != repo.common_dir
        || admin.parent() != Some(repo.common_dir.join("worktrees").as_path())
        || git(path, &["rev-parse", "--abbrev-ref", "HEAD"])? != b"HEAD\n"
    {
        return Err(Error::Conflict);
    }
    Ok(tree)
}

pub(super) fn create_worktree(repo: &GitCheckout, path: &Path) -> Result<String> {
    use std::os::unix::fs::DirBuilderExt;
    no_external_filters(&repo.root)?;
    let parent = path.parent().ok_or(Error::Conflict)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .map_err(|_| Error::Store)?;
    if parent.canonicalize().map_err(|_| Error::Conflict)? != parent {
        return Err(Error::Conflict);
    }
    if !path.try_exists().map_err(|_| Error::Git)? {
        execute(
            git_command(&repo.root)?
                .args(["worktree", "add", "--detach", "--"])
                .arg(path)
                .arg(&repo.commit),
        )?;
    }
    let tree = identify(repo, path)?;
    if tree.commit != repo.commit {
        return Err(Error::Conflict);
    }
    Ok(tree.commit)
}

pub(super) fn remove_worktree(repo: &GitCheckout, path: &Path) -> Result<()> {
    // 'worktree remove' prunes this one administrative entry. A global prune
    // would also modify unrelated user-managed worktrees.
    if path.try_exists().map_err(|_| Error::Git)? {
        identify(repo, path)?;
        execute(
            git_command(&repo.root)?
                .args(["worktree", "remove", "--force", "--"])
                .arg(path),
        )?;
    }
    Ok(())
}

pub(super) fn pristine(path: &Path) -> Result<bool> {
    Ok(git(path, &["status", "--porcelain", "--untracked-files=all"])?.is_empty())
}

pub(super) fn repin_worktree(repo: &GitCheckout, path: &Path, old: &str, new: &str) -> Result<()> {
    let pinned = identify(repo, path)?;
    if pinned.commit == new {
        return Ok(());
    }
    if pinned.commit != old || !pristine(path)? {
        return Err(Error::Conflict);
    }
    no_external_filters(path)?;
    git(
        path,
        &["checkout", "--no-overwrite-ignore", "--detach", new],
    )?;
    if identify(repo, path)?.commit != new {
        return Err(Error::Conflict);
    }
    Ok(())
}

// Compute the exact tree a normal 'git add -A' would commit without touching
// the real index (including staged, untracked and previously force-added files).
fn git_admin_file(path: &Path, name: &str) -> Result<PathBuf> {
    let repo = checkout_at(path)?;
    let raw = git(path, &["rev-parse", "--absolute-git-dir"])?;
    let admin = Path::new(
        std::str::from_utf8(&raw)
            .map_err(|_| Error::Git)?
            .trim_end(),
    );
    if admin.canonicalize().map_err(|_| Error::Conflict)? != admin
        || !(admin == repo.common_dir.as_path()
            || admin.parent() == Some(repo.common_dir.join("worktrees").as_path()))
    {
        return Err(Error::Conflict);
    }
    Ok(admin.join(name))
}

fn regular(path: &Path) -> Result<fs::File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| Error::Conflict)?;
    if !file.metadata().map_err(|_| Error::Git)?.is_file() {
        return Err(Error::Conflict);
    }
    Ok(file)
}

fn stage_copy(path: &Path, index: &Path) -> Result<String> {
    no_external_filters(path)?;
    if !git(path, &["ls-files", "-u", "-z"])?.is_empty() {
        return Err(Error::Conflict);
    }
    let mut actual = regular(&git_admin_file(path, "index")?)?;
    const MAX_INDEX: u64 = 128 * 1024 * 1024;
    let meta = actual.metadata().map_err(|_| Error::Git)?;
    if meta.len() > MAX_INDEX {
        return Err(Error::Conflict);
    }
    let mut copy = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(index)
        .map_err(|_| Error::Git)?;
    if io::copy(&mut (&mut actual).take(MAX_INDEX + 1), &mut copy).map_err(|_| Error::Git)?
        != meta.len()
    {
        return Err(Error::Conflict);
    }
    let alt = |args: &[&str]| -> Result<Vec<u8>> {
        execute(git_command(path)?.env("GIT_INDEX_FILE", index).args(args))
    };
    alt(&["add", "-A", "--", "."])?;
    oid(alt(&["write-tree"])?)
}

fn staged_tree(path: &Path) -> Result<String> {
    let dir = tempfile::tempdir().map_err(|_| Error::Git)?;
    stage_copy(path, &dir.path().join("index"))
}

fn files(path: &Path, base: &str, tree: &str) -> Result<Vec<String>> {
    git(
        path,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "-z",
            base,
            tree,
            "--",
        ],
    )?
    .split(|c| *c == 0)
    .filter(|p| !p.is_empty())
    .map(|p| String::from_utf8(p.to_vec()).map_err(|_| Error::Conflict))
    .collect()
}

pub(super) fn worktree_diff(path: &Path, base: &str) -> Result<WorktreeDiff> {
    use sakti_mission_diff::{Limits, WorktreeIdentity};
    use std::os::unix::fs::MetadataExt;
    let repo = checkout_at(path)?;
    if repo.commit != base {
        return Err(Error::Conflict);
    }
    // Never silently lose ignored drafts or smuggle them into a commit.
    // The agent may edit any non-.git path; explicitly unignore intended
    // additions (or remove scratch files) before offering a review.
    if !git(
        path,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
        ],
    )?
    .is_empty()
    {
        return Err(Error::Conflict);
    }
    let tree_oid = staged_tree(path)?;
    let changed_files = files(path, base, &tree_oid)?;
    if !changed_files.is_empty() {
        let attrs = execute(
            git_command(path)?
                .args(["check-attr", "-z", "filter", "working-tree-encoding", "--"])
                .args(&changed_files),
        )?;
        if attrs
            .split(|b| *b == 0)
            .skip(2)
            .step_by(3)
            .any(|v| !matches!(v, b"unspecified" | b"unset"))
        {
            return Err(Error::Conflict);
        }
    }
    let meta = fs::metadata(path).map_err(|_| Error::Conflict)?;
    let full = sakti_mission_diff::read_diff(
        &WorktreeIdentity {
            canonical_root: repo.root,
            canonical_common_dir: repo.common_dir,
            device: meta.dev(),
            inode: meta.ino(),
            expected_ref: "HEAD".into(),
            build_base_commit: base.into(),
        },
        Limits {
            max_entries: 512,
            max_patch_bytes_per_file: 32768,
            max_total_patch_bytes: 128 * 1024,
            timeout: Duration::from_secs(8),
        },
    )
    .map_err(|_| Error::Conflict)?;
    if [
        &full.integrated,
        &full.staged,
        &full.unstaged,
        &full.untracked,
    ]
    .iter()
    .any(|s| s.incomplete)
        || staged_tree(path)? != tree_oid
    {
        return Err(Error::Conflict);
    }
    Ok(WorktreeDiff {
        has_changes: !changed_files.is_empty(),
        changed_files,
        tree_oid,
        snapshot: crate::missions::diffs::wire::snapshot(full),
    })
}

fn regular_blob(entry: &[u8]) -> bool {
    entry.starts_with(b"100644 blob ") || entry.starts_with(b"100755 blob ")
}

pub(super) fn has_agents(path: &Path, tree: &str) -> Result<bool> {
    let entry = git(path, &["ls-tree", tree, "--", AGENTS])?;
    Ok(regular_blob(&entry))
}

pub(super) fn scripts(path: &Path, tree: &str) -> Result<Vec<Value>> {
    use crate::projects::settings::Settings;
    // Do not accept a symlink directory, ignored/missing config in the frozen
    // tree, or a working copy different from the exact reviewed blob.
    let file = safe_path(path, CONFIG)?;
    let disk = read(&file, CAP).map_err(|_| Error::Invalid)?;
    let entry = git(path, &["ls-tree", tree, "--", CONFIG])?;
    if !regular_blob(&entry) {
        return Err(Error::Invalid);
    }
    let raw = git(path, &["cat-file", "blob", &format!("{tree}:{CONFIG}")])?;
    if Some(raw.as_slice()) != disk.as_deref() {
        return Err(Error::Invalid);
    }
    let config: Settings = serde_json::from_slice(&raw).map_err(|_| Error::Invalid)?;
    if !config.valid() {
        return Err(Error::Invalid);
    }
    config
        .scripts
        .into_iter()
        .map(|s| serde_json::to_value(s).map_err(Error::from))
        .collect()
}

fn ordinary_checkout(root: &Path) -> Result<()> {
    for name in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
        "BISECT_START",
    ] {
        let raw = git(
            root,
            &["rev-parse", "--path-format=absolute", "--git-path", name],
        )?;
        if Path::new(
            std::str::from_utf8(&raw)
                .map_err(|_| Error::Git)?
                .trim_end(),
        )
        .try_exists()
        .map_err(|_| Error::Git)?
        {
            return Err(Error::Conflict);
        }
    }
    Ok(())
}

pub(super) fn candidate(root: &Path, base: &str, tree: &str, message: &str) -> Result<String> {
    if oid(git(root, &["rev-parse", &format!("{base}^{{tree}}")])?)? == tree {
        return Ok(base.into());
    }
    oid(execute(commit_command(root)?.args([
        "commit-tree",
        tree,
        "-p",
        base,
        "-m",
        message,
    ]))?)
}

fn overlaps(path: &str, protected: &[&str]) -> bool {
    let path = Path::new(path);
    protected
        .iter()
        .map(Path::new)
        .any(|other| path.starts_with(other) || other.starts_with(path))
}

fn descends_from(root: &Path, tip: &str, base: &str) -> bool {
    git(root, &["merge-base", base, tip])
        .and_then(oid)
        .as_deref()
        .ok()
        == Some(base)
}

fn completion_collision(reason: &str, paths: &[String]) -> Error {
    let names = paths
        .iter()
        .take(5)
        .map(|path| format!("{path:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    let remaining = paths.len().saturating_sub(5);
    let suffix = if remaining > 0 {
        format!(" and {remaining} more")
    } else {
        String::new()
    };
    Error::CompletionConflict(format!(
        "{reason} {names}{suffix}. Your onboarding draft is saved."
    ))
}

pub(super) fn completion_candidate(
    repo: &GitCheckout,
    base: &str,
    review: &WorktreeDiff,
) -> Result<String> {
    let root = &repo.root;
    no_external_filters(root)?;
    ordinary_checkout(root)?;
    let parent = &repo.commit;
    let tree = if parent == base {
        review.tree_oid.clone()
    } else {
        if !descends_from(root, parent, base) {
            return Err(Error::CompletionConflict(
                "The checked-out branch no longer descends from the onboarding baseline. Your onboarding draft is saved.".into(),
            ));
        }
        // The setup files are part of the review even when their bytes were
        // already correct in the original checkout.
        let protected: Vec<_> = review
            .changed_files
            .iter()
            .map(String::as_str)
            .chain([AGENTS, CONFIG])
            .collect();
        let conflicts: Vec<_> = files(root, base, parent)?
            .into_iter()
            .filter(|path| overlaps(path, &protected))
            .collect();
        if !conflicts.is_empty() {
            return Err(completion_collision(
                "The checked-out branch changed the reviewed paths",
                &conflicts,
            ));
        }
        // Combine whole tree entries without writing the real index or working
        // tree. Resolve one-sided deletions as well as one-sided additions.
        let temp = tempfile::tempdir().map_err(|_| Error::Git)?;
        let index = temp.path().join("index");
        let alt =
            |args: &[&str]| execute(git_command(root)?.env("GIT_INDEX_FILE", &index).args(args));
        alt(&[
            "read-tree",
            "-i",
            "-m",
            "--aggressive",
            "--no-sparse-checkout",
            base,
            parent,
            &review.tree_oid,
        ])?;
        let tree = oid(alt(&["write-tree"])?)?;
        let delta = |from: &str, to: &str| {
            git(
                root,
                &[
                    "diff",
                    "--raw",
                    "--no-abbrev",
                    "--no-renames",
                    "--no-ext-diff",
                    "--no-textconv",
                    "-z",
                    from,
                    to,
                    "--",
                ],
            )
        };
        if delta(base, &review.tree_oid)? != delta(parent, &tree)? {
            return Err(Error::CompletionConflict(
                "The reviewed changes could not be applied exactly. Your onboarding draft is saved."
                    .into(),
            ));
        }
        tree
    };
    candidate(root, parent, &tree, "chore: configure Sakti onboarding")
}

pub(super) fn dirty_candidate(repo: &GitCheckout, token: &str, message: &str) -> Result<String> {
    ordinary_checkout(&repo.root)?;
    let first = changes(repo)?;
    if first.token != token || !first.can_commit || first.entries.is_empty() {
        return Err(Error::Conflict);
    }
    let tree = staged_tree(&repo.root)?;
    if changes(repo)?.token != token {
        return Err(Error::Conflict);
    }
    candidate(&repo.root, &repo.commit, &tree, message)
}

// The candidate was authorized by the HTTP endpoint and journaled before any
// main-checkout mutation. update-ref uses compare-and-swap and never writes a
// checkout file. A retry after a crash never commits later edits.
struct IndexJournal {
    path: PathBuf,
    index_lock: PathBuf,
    head_lock: PathBuf,
    keep: bool,
}

fn identical(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Ok(a), Ok(b)) = (fs::symlink_metadata(a), fs::symlink_metadata(b)) else {
        return false;
    };
    a.is_file() && b.is_file() && a.dev() == b.dev() && a.ino() == b.ino()
}

impl IndexJournal {
    fn claim(&self, lock: &Path) -> Result<()> {
        match fs::hard_link(&self.path, lock) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && identical(lock, &self.path) => {
                Ok(())
            }
            _ => Err(Error::Conflict),
        }
    }
}
impl Drop for IndexJournal {
    fn drop(&mut self) {
        if !self.keep {
            for lock in [&self.index_lock, &self.head_lock] {
                if identical(lock, &self.path) {
                    let _ = fs::remove_file(lock);
                }
            }
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub(super) fn commit_main_checkout_changes(
    repo: &GitCheckout,
    draft: &Path,
    branch_name: &str,
    base: &str,
    token: &str,
    target: &str,
) -> Result<()> {
    let root = &repo.root;
    no_external_filters(root)?;
    if identify(repo, draft).is_err() || branch(repo)? != branch_name || target == base {
        return Err(Error::Conflict);
    }
    let index = git_admin_file(root, "index")?;
    let admin = index.parent().ok_or(Error::Conflict)?;
    let mut journal = IndexJournal {
        path: admin.join(format!("sakti-onboarding-{target}.index")),
        index_lock: admin.join("index.lock"),
        head_lock: admin.join("HEAD.lock"),
        keep: true,
    };
    // If the ref advanced but publication was interrupted, only our own
    // hard-linked lock may be published. Never touch a re-created index/lock.
    if repo.commit == target {
        if !journal.path.try_exists().map_err(|_| Error::Git)? {
            return Ok(());
        }
        if identical(&index, &journal.path) {
            journal.keep = false;
            return Ok(());
        }
        if !identical(&journal.index_lock, &journal.path)
            || !identical(&journal.head_lock, &journal.path)
        {
            return Err(Error::Conflict);
        }
        fs::rename(&journal.index_lock, &index).map_err(|_| Error::Git)?;
        journal.keep = false;
        return Ok(());
    }
    ordinary_checkout(root)?;
    if repo.commit != base || changes(repo)?.token != token {
        return Err(Error::Conflict);
    }
    let expected = oid(git(root, &["rev-parse", &format!("{target}^{{tree}}")])?)?;
    // Prepare outside the actual index. No target checkout file is ever written.
    let dir = tempfile::TempDir::new_in(admin).map_err(|_| Error::Git)?;
    let sealed = dir.path().join("index");
    if stage_copy(root, &sealed)? != expected {
        return Err(Error::Conflict);
    }
    let file = regular(&sealed)?;
    file.set_permissions(
        regular(&index)?
            .metadata()
            .map_err(|_| Error::Git)?
            .permissions(),
    )
    .map_err(|_| Error::Git)?;
    file.sync_all().map_err(|_| Error::Git)?;
    match fs::hard_link(&sealed, &journal.path) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            // Recovery before CAS: verify the journal's index independently.
            let other = dir.path().join("recovered");
            let mut copy = fs::File::create(&other).map_err(|_| Error::Git)?;
            io::copy(&mut regular(&journal.path)?, &mut copy).map_err(|_| Error::Git)?;
            if oid(execute(
                git_command(root)?
                    .env("GIT_INDEX_FILE", other)
                    .arg("write-tree"),
            )?)? != expected
            {
                return Err(Error::Conflict);
            }
        }
        _ => return Err(Error::Git),
    }
    journal.keep = false;
    journal.claim(&journal.index_lock)?;
    journal.claim(&journal.head_lock)?;
    if branch(repo)? != branch_name
        || changes(repo)?.token != token
        || staged_tree(root)? != expected
    {
        return Err(Error::Conflict);
    }
    // Updating from the detached worktree avoids Git trying to lock the
    // primary HEAD reflog. The primary symbolic HEAD and index are held;
    // CAS protects the named branch against other worktrees.
    journal.keep = true;
    if let Err(e) = git(
        draft,
        &[
            "update-ref",
            "-m",
            "Sakti: confirmed existing changes",
            branch_name,
            target,
            base,
        ],
    ) {
        // A timeout can occur after Git updated the ref. Preserve our exact index
        // until the actual branch is known; only a definite failed CAS unlocks.
        if checkout_at(root)
            .is_ok_and(|r| r.commit == base && branch(&r).is_ok_and(|b| b == branch_name))
        {
            journal.keep = false;
        }
        return Err(e);
    }
    fs::rename(&journal.index_lock, &index).map_err(|_| Error::Git)?;
    journal.keep = false;
    Ok(())
}

pub(super) fn commit_and_integrate_worktree(
    repo: &GitCheckout,
    path: &Path,
    base: &str,
    branch_name: &str,
    review: &WorktreeDiff,
    expected_head: &str,
    target: &str,
) -> Result<()> {
    no_external_filters(&repo.root)?;
    ordinary_checkout(&repo.root)?;
    if identify(repo, path)?.commit != base || staged_tree(path)? != review.tree_oid {
        return Err(Error::Conflict);
    }
    let live = checkout_at(&repo.root)?;
    if live.common_dir != repo.common_dir || branch(&live)? != branch_name {
        return Err(Error::Conflict);
    }
    // A later commit can follow a completed merge before the Host saves Done.
    // The exact journaled commit in history is proof that Git already landed it.
    if live.commit == target
        || (target != expected_head && descends_from(&repo.root, &live.commit, target))
    {
        return Ok(());
    }
    if live.commit != expected_head {
        return Err(Error::CompletionConflict(
            "The checkout moved during completion. Your onboarding draft is saved.".into(),
        ));
    }
    if !review.changed_files.is_empty() {
        let protected: Vec<_> = review.changed_files.iter().map(String::as_str).collect();
        let roots: std::collections::BTreeSet<_> = protected
            .iter()
            .filter_map(|path| path.split('/').next())
            .collect();
        let mut cmd = git_command(&repo.root)?;
        let status = execute(
            cmd.args([
                "status",
                "--porcelain=v1",
                "-z",
                "--no-renames",
                "--untracked-files=all",
                "--ignored=matching",
                "--",
            ])
            .args(roots),
        )?;
        let conflicts: Vec<_> = std::str::from_utf8(&status)
            .map_err(|_| Error::Git)?
            .split_terminator('\0')
            .filter_map(|entry| entry.get(3..))
            .filter(|path| overlaps(path, &protected))
            .map(str::to_owned)
            .collect();
        if !conflicts.is_empty() {
            return Err(completion_collision(
                "Local files would be overwritten at",
                &conflicts,
            ));
        }
    }
    // Git refuses index/working-copy collisions and ignored-path overwrites.
    git(
        &repo.root,
        &[
            "merge",
            "--ff-only",
            "--no-autostash",
            "--no-overwrite-ignore",
            "--no-edit",
            target,
        ],
    )?;
    let after = checkout_at(&repo.root)?;
    if after.commit != target || branch(&after)? != branch_name {
        return Err(Error::Conflict);
    }
    Ok(())
}
