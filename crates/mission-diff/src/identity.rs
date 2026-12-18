use std::{
    ffi::OsStr,
    fs,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    time::Instant,
};

use crate::{
    DiffError::{self, BaseUnavailable, GitFailed, InvalidInput, WorktreeUnavailable},
    Limits, WorktreeIdentity,
    files::Stamp,
    git::Git,
};

#[derive(PartialEq, Eq)]
pub(crate) struct State {
    pub head: String,
    index: PathBuf,
    stamp: Option<Stamp>,
}

pub(crate) fn deadline(identity: &WorktreeIdentity, limits: Limits) -> Result<Instant, DiffError> {
    let branch = &identity.expected_ref;
    if limits.timeout.is_zero()
        || !identity.canonical_root.is_absolute()
        || !identity.canonical_common_dir.is_absolute()
        || (branch != "HEAD" && !branch.starts_with("refs/heads/"))
        || branch.len() > 4096
        || branch.contains('\0')
    {
        return Err(InvalidInput);
    }
    Instant::now()
        .checked_add(limits.timeout)
        .ok_or(InvalidInput)
}

fn canonical(path: &Path) -> Result<(), DiffError> {
    let resolved = fs::canonicalize(path).map_err(|_| WorktreeUnavailable)?;
    if resolved.as_os_str() != path.as_os_str() {
        return Err(WorktreeUnavailable);
    }
    Ok(())
}

fn line(bytes: &[u8]) -> Result<&[u8], DiffError> {
    bytes.strip_suffix(b"\n").ok_or(GitFailed)
}

fn git_path(git: &Git<'_>, args: &[&str]) -> Result<PathBuf, DiffError> {
    let out = git.probe(args)?.ok_or(WorktreeUnavailable)?;
    let path = PathBuf::from(OsStr::from_bytes(line(&out)?));
    if !path.is_absolute() {
        return Err(WorktreeUnavailable);
    }
    Ok(path)
}

pub(crate) fn verify_checkout(git: &Git<'_>, identity: &WorktreeIdentity) -> Result<(), DiffError> {
    git.check()?;
    canonical(git.root)?;
    canonical(&identity.canonical_common_dir)?;
    let stat = fs::metadata(git.root).map_err(|_| WorktreeUnavailable)?;
    if !stat.is_dir() || (stat.dev(), stat.ino()) != (identity.device, identity.inode) {
        return Err(WorktreeUnavailable);
    }
    let marker = fs::symlink_metadata(git.root.join(".git")).map_err(|_| WorktreeUnavailable)?;
    if !marker.is_dir() && !marker.is_file() {
        return Err(WorktreeUnavailable);
    }
    let root = git_path(git, &["rev-parse", "--show-toplevel"])?;
    let common = git_path(
        git,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    if root.as_os_str() != git.root.as_os_str() || common != identity.canonical_common_dir {
        return Err(WorktreeUnavailable);
    }
    let branch = git.probe(&["symbolic-ref", "--quiet", "HEAD"])?;
    if identity.expected_ref == "HEAD" {
        if branch.is_some()
            || git
                .probe(&["rev-parse", "--verify", "HEAD^{commit}"])?
                .as_deref()
                .map(line)
                .transpose()?
                != Some(identity.build_base_commit.as_bytes())
        {
            return Err(WorktreeUnavailable);
        }
    } else if branch.as_deref().map(line).transpose()? != Some(identity.expected_ref.as_bytes()) {
        return Err(WorktreeUnavailable);
    }
    Ok(())
}

pub(crate) fn verify(git: &Git<'_>, identity: &WorktreeIdentity) -> Result<State, DiffError> {
    verify_checkout(git, identity)?;
    git.check_config()?;
    let format = git
        .probe(&["rev-parse", "--show-object-format=storage"])?
        .ok_or(GitFailed)?;
    let len = match line(&format)? {
        b"sha1" => 40,
        b"sha256" => 64,
        _ => return Err(GitFailed),
    };
    let base = &identity.build_base_commit;
    if base.len() != len || !base.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(BaseUnavailable);
    }
    // Do not peel tags or trust revision syntax, short hashes or refs whose
    // names merely look like object IDs.
    if git.probe(&["cat-file", "-t", base])?.as_deref() != Some(b"commit\n") {
        return Err(BaseUnavailable);
    }
    let resolved = git
        .probe(&["rev-parse", "--verify", &format!("{base}^{{commit}}")])?
        .ok_or(BaseUnavailable)?;
    if !line(&resolved)?.eq_ignore_ascii_case(base.as_bytes()) {
        return Err(BaseUnavailable);
    }
    let head = git
        .probe(&["rev-parse", "--verify", "HEAD^{commit}"])?
        .ok_or(WorktreeUnavailable)?;
    let head = line(&head)?;
    if head.len() != len || !head.iter().all(u8::is_ascii_hexdigit) {
        return Err(GitFailed);
    }
    let index = git_path(
        git,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    )?;
    let stamp = match index.symlink_metadata() {
        Ok(meta) if meta.is_file() => Some(Stamp::from(&meta)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        _ => return Err(WorktreeUnavailable),
    };
    Ok(State {
        head: String::from_utf8(head.to_vec()).map_err(|_| GitFailed)?,
        index,
        stamp,
    })
}
