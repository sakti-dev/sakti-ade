use std::{
    collections::BTreeSet,
    fs::File,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::Instant,
};

use crate::{DiffError, WorktreeIdentity, files, git::Git, identity};

const PATH_BYTES: usize = 4096;
const LIST_BYTES: usize = 1024 * 1024;
const LIST_ENTRIES: usize = 4096;
const SOURCE_BYTES: usize = 256 * 1024;

pub enum WorktreeFiles {
    List {
        paths: Vec<String>,
        incomplete: bool,
    },
    Text(String),
    Unreadable,
}

fn valid_path(path: &str) -> bool {
    path.len() <= PATH_BYTES
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git"))
}

fn list(git: &Git<'_>, root: &File) -> Result<WorktreeFiles, DiffError> {
    let listing = git.capture(
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
        None,
        LIST_BYTES,
    )?;
    let mut paths = BTreeSet::new();
    let mut incomplete = listing.clipped;
    for item in listing.bytes.split_inclusive(|byte| *byte == 0) {
        git.check()?;
        let Some(path) = item
            .strip_suffix(&[0])
            .and_then(|p| std::str::from_utf8(p).ok())
        else {
            incomplete = true;
            continue;
        };
        if !valid_path(path) {
            incomplete = true;
            continue;
        }
        if !files::pin(root, Path::new(path))
            .and_then(|file| file.metadata())
            .is_ok_and(|meta| meta.is_file())
        {
            continue;
        }
        if paths.len() == LIST_ENTRIES && !paths.contains(path) {
            incomplete = true;
            break;
        }
        paths.insert(path.to_owned());
    }
    Ok(WorktreeFiles::List {
        paths: paths.into_iter().collect(),
        incomplete,
    })
}

fn text(root: &File, path: &str) -> Option<String> {
    let handle = files::pin(root, Path::new(path)).ok()?;
    let before = handle.metadata().ok()?;
    if !before.is_file() || before.len() > SOURCE_BYTES as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(files::via_fd(&handle))
        .ok()?
        .take(SOURCE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let after = handle.metadata().ok()?;
    if files::Stamp::from(&before) != files::Stamp::from(&after)
        || bytes.len() > SOURCE_BYTES
        || bytes.contains(&0)
    {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Lists tracked and unignored files, or reads one regular UTF-8 file beneath
/// the pinned Mission tree. Symlinks and Git metadata are excluded.
///
/// # Errors
/// Returns a typed error for invalid paths, changed or unavailable worktrees,
/// Git failures, or expiration of the shared deadline.
pub fn read_worktree_files(
    tree: &WorktreeIdentity,
    path: Option<&str>,
    deadline: Instant,
) -> Result<WorktreeFiles, DiffError> {
    if path.is_some_and(|p| !valid_path(p)) {
        return Err(DiffError::InvalidInput);
    }
    let git = Git {
        root: &tree.canonical_root,
        deadline,
    };
    identity::verify_checkout(&git, tree)?;
    let root = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(git.root)
        .map_err(|_| DiffError::WorktreeUnavailable)?;
    let meta = root
        .metadata()
        .map_err(|_| DiffError::WorktreeUnavailable)?;
    if (meta.dev(), meta.ino()) != (tree.device, tree.inode) {
        return Err(DiffError::ChangedDuringRead);
    }
    let result = match path {
        Some(path) => Ok(text(&root, path).map_or(WorktreeFiles::Unreadable, WorktreeFiles::Text)),
        None => list(&git, &root),
    };
    identity::verify_checkout(&git, tree).map_err(|error| match error {
        DiffError::WorktreeUnavailable => DiffError::ChangedDuringRead,
        other => other,
    })?;
    git.check()?;
    result
}
