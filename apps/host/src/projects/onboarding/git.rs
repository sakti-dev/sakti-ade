//! Onboarding is the only caller that may write these reviewed setup files.
use crate::projects::git::{GitCheckout, command, run};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use super::{Error, Files, Result};

pub(super) const AGENTS: &str = "AGENTS.md";
pub(super) const CONFIG: &str = ".agents/sakti.json";
const CAP: usize = 1024 * 1024;

fn git_command(root: &Path) -> Result<Command> {
    let mut cmd = command().map_err(|_| Error::Git)?;
    cmd.arg("-C").arg(root).arg("--literal-pathspecs");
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

#[derive(Serialize)]
pub(super) struct Changes {
    pub token: String,
    pub entries: Vec<String>,
    pub can_commit: bool,
}

pub(super) fn changes(repo: &GitCheckout) -> Result<Changes> {
    let root = &repo.root;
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
    for item in status
        .split(|byte| *byte == 0)
        .filter(|item| !item.is_empty())
    {
        let entry = std::str::from_utf8(item).map_err(|_| Error::Git)?;
        let path = entry.get(3..).ok_or(Error::Git)?;
        if entries.len() == 512 {
            return Err(Error::Git);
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

pub(super) fn commit_existing(root: &Path) -> Result<()> {
    let mut commit = commit_command(root)?;
    git(root, &["add", "-A", "--", "."])?;
    execute(commit.args([
        "commit",
        "-m",
        "chore: save changes before Sakti onboarding",
    ]))?;
    Ok(())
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

pub(super) fn evidence(root: &Path) -> Result<(bool, bool, String)> {
    let exists = |path| -> Result<bool> {
        let path = safe_path(root, path)?;
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() => Ok(true),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
            _ => Err(Error::Conflict),
        }
    };
    let mut data = std::collections::BTreeMap::new();
    for file in [
        "README.md",
        "package.json",
        "Cargo.toml",
        "pyproject.toml",
        "go.mod",
        "Makefile",
        "flake.nix",
        AGENTS,
    ] {
        if let Ok(Some(bytes)) = read(&root.join(file), 8192)
            && let Ok(text) = String::from_utf8(bytes)
        {
            data.insert(file, text);
        }
    }
    let locks: Vec<_> = [
        "bun.lock",
        "bun.lockb",
        "pnpm-lock.yaml",
        "package-lock.json",
        "yarn.lock",
        "uv.lock",
        "Cargo.lock",
    ]
    .into_iter()
    .filter(|file| root.join(file).is_file())
    .collect();
    Ok((
        exists(AGENTS)?,
        exists(CONFIG)? || exists(".agents/scripts.json")?,
        serde_json::json!({"files": data, "lockfiles": locks}).to_string(),
    ))
}

fn index_entry(root: &Path, path: &str) -> Result<Vec<u8>> {
    git(root, &["ls-files", "--stage", "--", path])
}

pub(super) fn complete(repo: &GitCheckout, expected_branch: &str, files: &Files) -> Result<()> {
    if branch(repo)? != expected_branch {
        return Err(Error::Conflict);
    }
    let mut pending = Vec::new();
    for (relative, content) in files.entries() {
        let path = safe_path(&repo.root, relative)?;
        let working = read(&path, CAP).map_err(|_| Error::Conflict)?;
        let expected = content.as_bytes();
        // A committed blob can be considered complete only if both worktree and
        // index still agree. A staged replacement is the user's work.
        let head = git(&repo.root, &["ls-tree", "HEAD", "--", relative])?;
        let index = index_entry(&repo.root, relative)?;
        if !head.is_empty() {
            let blob = git(&repo.root, &["show", &format!("HEAD:{relative}")])?;
            let staged = git(&repo.root, &["diff", "--cached", "--raw", "--", relative])?;
            let same_content = blob == expected
                || (relative == CONFIG
                    && serde_json::from_slice::<serde_json::Value>(&blob).is_ok_and(|value| {
                        serde_json::from_str::<serde_json::Value>(&content)
                            .is_ok_and(|reviewed| value == reviewed)
                    }));
            if !head.starts_with(b"100644 blob ")
                || !same_content
                || working.as_deref() != Some(blob.as_slice())
                || !staged.is_empty()
            {
                return Err(Error::Conflict);
            }
            continue;
        }
        if working
            .as_deref()
            .is_some_and(|current| current != expected)
        {
            return Err(Error::Conflict);
        }
        if !index.is_empty() {
            let staged = git(&repo.root, &["show", &format!(":{relative}")])?;
            let intent_to_add = staged.is_empty()
                && working.as_deref() == Some(expected)
                && git(
                    &repo.root,
                    &[
                        "diff",
                        "--cached",
                        "--ita-invisible-in-index",
                        "--raw",
                        "--",
                        relative,
                    ],
                )?
                .is_empty();
            if !index.starts_with(b"100644 ") || (staged != expected && !intent_to_add) {
                return Err(Error::Conflict);
            }
        }
        pending.push((relative, path, content, working.is_none()));
    }
    if pending.is_empty() {
        return Ok(());
    }
    let mut commit = commit_command(&repo.root)?;
    for (relative, ..) in &pending {
        let attributes = git(
            &repo.root,
            &[
                "check-attr",
                "-z",
                "filter",
                "working-tree-encoding",
                "--",
                relative,
            ],
        )?;
        if attributes
            .split(|byte| *byte == 0)
            .skip(2)
            .step_by(3)
            .any(|value| !matches!(value, b"unspecified" | b"unset"))
        {
            return Err(Error::Conflict);
        }
    }
    for (_, path, content, missing) in &pending {
        if *missing {
            let parent = path.parent().ok_or(Error::Conflict)?;
            fs::create_dir_all(parent).map_err(|_| Error::Conflict)?;
            if !fs::symlink_metadata(parent).is_ok_and(|meta| meta.is_dir() && !meta.is_symlink()) {
                return Err(Error::Conflict);
            }
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(path)
                .map_err(|_| Error::Conflict)?;
            file.write_all(content.as_bytes()).map_err(|_| Error::Git)?;
        }
    }
    let names: Vec<_> = pending.iter().map(|(path, ..)| *path).collect();
    let mut add = vec!["add", "-N", "--"];
    add.extend_from_slice(&names);
    git(&repo.root, &add)?;
    execute(
        commit
            .args([
                "commit",
                "--only",
                "-m",
                "chore: configure Sakti onboarding",
                "--",
            ])
            .args(names),
    )?;
    Ok(())
}
