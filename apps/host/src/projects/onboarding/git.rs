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

use super::{Edit, Error, Result};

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

#[derive(Serialize)]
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

pub(super) fn worktree(repo: &GitCheckout, path: &Path) -> Result<()> {
    no_external_filters(&repo.root)?;
    let common = &repo.common_dir;
    if !path.exists() {
        execute(
            git_command(&repo.root)?
                .args(["worktree", "add", "--detach", "--"])
                .arg(path)
                .arg(&repo.commit),
        )?;
    }
    let tree = crate::projects::git::checkout(path).map_err(|_| Error::Conflict)?;
    if tree.root != path || tree.common_dir != *common || tree.commit != repo.commit {
        return Err(Error::Conflict);
    }
    Ok(())
}

pub(super) fn identify(repo: &GitCheckout, path: &Path) -> Result<GitCheckout> {
    let tree = crate::projects::git::checkout(path).map_err(|_| Error::Conflict)?;
    if tree.root != path || tree.common_dir != repo.common_dir {
        return Err(Error::Conflict);
    }
    Ok(tree)
}

pub(super) fn relative(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 512
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git"))
}

pub(super) fn inspect(repo: &GitCheckout, args: &serde_json::Value) -> Option<serde_json::Value> {
    use serde_json::json;
    let args = args.as_object()?;
    let path = match (args.len(), args.get("path")) {
        (0, _) => "",
        (1, Some(path)) if relative(path.as_str()?) => path.as_str()?,
        _ => return None,
    };
    let name = if path.is_empty() {
        format!("{}^{{tree}}", repo.commit)
    } else {
        format!("{}:{path}", repo.commit)
    };
    let kind = git(&repo.root, &["cat-file", "-t", &name]).ok()?;
    match kind.as_slice() {
        b"tree\n" => {
            let listing = git(&repo.root, &["ls-tree", "-z", &name]).ok()?;
            let entries: Vec<_> = listing
                .split(|byte| *byte == 0)
                .filter(|entry| !entry.is_empty())
                .filter_map(|entry| {
                    let (meta, name) = std::str::from_utf8(entry).ok()?.split_once('\t')?;
                    let kind = if meta.starts_with("040000 tree ") {
                        "directory"
                    } else if meta.starts_with("100") {
                        "file"
                    } else {
                        return None;
                    };
                    relative(name).then(|| json!({"name":name,"kind":kind}))
                })
                .take(129)
                .collect();
            Some(
                json!({"path":path,"commit":repo.commit,"entries":&entries[..entries.len().min(128)],"truncated":entries.len()>128}),
            )
        }
        b"blob\n" => {
            let size = git(&repo.root, &["cat-file", "-s", &name]).ok()?;
            if std::str::from_utf8(&size)
                .ok()?
                .trim()
                .parse::<usize>()
                .ok()?
                > 32 * 1024
            {
                return Some(
                    json!({"path":path,"error":"File exceeds the 32 KiB inspection limit."}),
                );
            }
            let bytes = git(&repo.root, &["cat-file", "blob", &name]).ok()?;
            let text = std::str::from_utf8(&bytes).ok()?.trim_end();
            (!text.contains('\0')).then(|| json!({"path":path,"commit":repo.commit,"text":text}))
        }
        _ => None,
    }
}

pub(super) fn research_context(repo: &GitCheckout) -> String {
    use serde_json::{Value, json};
    let mut evidence = Vec::new();
    let Some(root) = inspect(repo, &json!({})) else {
        return "Project evidence is unavailable. Ask the user for the missing facts.".into();
    };
    let root_sources = root["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let name = entry["name"].as_str()?;
            let extension = name.rsplit_once('.')?.1;
            (entry["kind"] == "file"
                && matches!(
                    extension,
                    "sh" | "rs" | "ts" | "js" | "py" | "go" | "rb" | "java"
                ))
            .then_some(name)
        })
        .take(3);
    let sources = [
        "AGENTS.md",
        "README.md",
        "package.json",
        "Cargo.toml",
        "pyproject.toml",
        "go.mod",
        "Makefile",
        "flake.nix",
        CONFIG,
        ".agents/scripts.json",
    ];
    let nested = git(
        &repo.root,
        &[
            "ls-tree",
            "-r",
            "--name-only",
            "-z",
            &repo.commit,
            "--",
            "src",
            "app",
            "apps",
            "crates",
            "test",
            "tests",
            ".github/workflows",
        ],
    )
    .unwrap_or_default();
    let mut sampled_dirs = std::collections::HashSet::new();
    let nested = nested
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let path = std::str::from_utf8(entry).ok()?;
            let (top, _) = path.split_once('/')?;
            let file = path.rsplit('/').next()?;
            let entry_point =
                file.starts_with("main.") || file.starts_with("lib.") || file.starts_with("index.");
            let test_or_ci =
                path.starts_with(".github/workflows/") || top == "tests" || top == "test";
            (relative(path) && (entry_point || test_or_ci) && sampled_dirs.insert(top))
                .then_some(path)
        })
        .take(5);
    let mut used = 0;
    for path in sources.into_iter().chain(root_sources).chain(nested) {
        if let Some(mut item) = inspect(repo, &json!({"path":path}))
            && let Some(text) = item["text"].as_str()
        {
            let end = (8192 - used).min(text.len());
            let end = text.floor_char_boundary(end);
            let clipped = end < text.len();
            item["text"] = Value::String(text[..end].into());
            item["truncated"] = json!(clipped);
            evidence.push(item);
            used += end;
            if used >= 8192 {
                break;
            }
        }
    }
    json!({"root":root,"files":evidence}).to_string()
}

fn edit_path(root: &Path, relative: &str) -> Result<PathBuf> {
    let mut path = root.to_owned();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let directory = parts.peek().is_some();
        match fs::symlink_metadata(&path) {
            Ok(meta) if directory && meta.is_dir() || !directory && meta.is_file() => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(Error::Conflict),
        }
    }
    Ok(path)
}

fn approved_status(repo: &GitCheckout, edits: &[Edit], base: &str) -> Result<()> {
    check_changed_paths(repo, edits, base)?;
    verify_contents(&repo.root, edits)
}

fn check_changed_paths(repo: &GitCheckout, edits: &[Edit], base: &str) -> Result<()> {
    no_external_filters(&repo.root)?;
    let paths = edits
        .iter()
        .map(|edit| edit.path.as_bytes())
        .collect::<Vec<_>>();
    let mut changed = git(
        &repo.root,
        &[
            "diff",
            "--no-ext-diff",
            "--name-only",
            "--no-renames",
            "-z",
            base,
            "--",
        ],
    )?;
    changed.extend(git(
        &repo.root,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )?);
    changed.extend(git(
        &repo.root,
        &[
            "diff",
            "--cached",
            "--no-ext-diff",
            "--name-only",
            "--no-renames",
            "-z",
            base,
            "--",
        ],
    )?);
    if changed
        .split(|byte| *byte == 0)
        .any(|path| !path.is_empty() && !paths.contains(&path))
    {
        return Err(Error::Conflict);
    }
    Ok(())
}

fn verify_contents(root: &Path, edits: &[Edit]) -> Result<()> {
    for edit in edits {
        let actual = read(&edit_path(root, &edit.path)?, CAP).map_err(|_| Error::Conflict)?;
        if actual.as_deref() != edit.content.as_deref().map(str::as_bytes) {
            return Err(Error::Conflict);
        }
    }
    Ok(())
}

fn verify_committed(repo: &GitCheckout, base: &str, edits: &[Edit]) -> Result<()> {
    for edit in edits {
        let entry = git(&repo.root, &["ls-tree", &repo.commit, "--", &edit.path])?;
        let Some(content) = &edit.content else {
            if !entry.is_empty() {
                return Err(Error::Conflict);
            }
            continue;
        };
        let original = git(&repo.root, &["ls-tree", base, "--", &edit.path])?;
        let mode = if original.starts_with(b"100755 blob ") {
            b"100755 blob "
        } else {
            b"100644 blob "
        };
        if !entry.starts_with(mode)
            || git(
                &repo.root,
                &[
                    "cat-file",
                    "blob",
                    &format!("{}:{}", repo.commit, edit.path),
                ],
            )? != content.as_bytes()
        {
            return Err(Error::Conflict);
        }
    }
    Ok(())
}

pub(super) fn materialize(repo: &GitCheckout, base: &str, edits: &[Edit]) -> Result<()> {
    if repo.commit != base {
        return Err(Error::Conflict);
    }
    check_changed_paths(repo, edits, base)?;
    let mut additions = Vec::new();
    for edit in edits {
        let path = edit_path(&repo.root, &edit.path)?;
        let attributes = git(
            &repo.root,
            &[
                "check-attr",
                "-z",
                "filter",
                "working-tree-encoding",
                "--",
                &edit.path,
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
        let actual = read(&path, CAP).map_err(|_| Error::Conflict)?;
        let tracked = git(&repo.root, &["ls-tree", base, "--", &edit.path])?;
        let original = if tracked.is_empty() {
            if edit.content.is_some() {
                additions.push(edit.path.as_str());
            }
            None
        } else if tracked.starts_with(b"100644 blob ") || tracked.starts_with(b"100755 blob ") {
            Some(git(
                &repo.root,
                &["cat-file", "blob", &format!("{base}:{}", edit.path)],
            )?)
        } else {
            return Err(Error::Conflict);
        };
        if actual != original && actual.as_deref() != edit.content.as_deref().map(str::as_bytes) {
            return Err(Error::Conflict);
        }
    }
    for edit in edits {
        let path = edit_path(&repo.root, &edit.path)?;
        if let Some(content) = &edit.content {
            fs::create_dir_all(path.parent().ok_or(Error::Conflict)?).map_err(|_| Error::Git)?;
            let mut temp = tempfile::NamedTempFile::new_in(path.parent().ok_or(Error::Conflict)?)
                .map_err(|_| Error::Git)?;
            if let Ok(metadata) = fs::metadata(&path) {
                temp.as_file()
                    .set_permissions(metadata.permissions())
                    .map_err(|_| Error::Git)?;
            } else {
                use std::os::unix::fs::PermissionsExt;
                temp.as_file()
                    .set_permissions(fs::Permissions::from_mode(0o644))
                    .map_err(|_| Error::Git)?;
            }
            temp.write_all(content.as_bytes()).map_err(|_| Error::Git)?;
            temp.persist(path).map_err(|_| Error::Git)?;
        } else if let Err(error) = fs::remove_file(path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(Error::Git);
        }
    }
    if !additions.is_empty() {
        execute(
            git_command(&repo.root)?
                .args(["add", "--intent-to-add", "--force", "--"])
                .args(additions),
        )?;
    }
    approved_status(repo, edits, base)
}

pub(super) fn reviewed(
    tree: &GitCheckout,
    base: &str,
    edits: &[Edit],
) -> Result<serde_json::Value> {
    use sakti_mission_diff::{Limits, WorktreeIdentity};
    use std::os::unix::fs::MetadataExt;
    if tree.commit != base {
        return Err(Error::Conflict);
    }
    approved_status(tree, edits, base)?;
    let meta = fs::metadata(&tree.root).map_err(|_| Error::Conflict)?;
    let diff = sakti_mission_diff::read_diff(
        &WorktreeIdentity {
            canonical_root: tree.root.clone(),
            canonical_common_dir: tree.common_dir.clone(),
            device: meta.dev(),
            inode: meta.ino(),
            expected_ref: "HEAD".into(),
            build_base_commit: base.into(),
        },
        Limits {
            max_entries: 64,
            max_patch_bytes_per_file: 32768,
            max_total_patch_bytes: 128 * 1024,
            timeout: Duration::from_secs(8),
        },
    )
    .map_err(|_| Error::Git)?;
    Ok(crate::missions::diffs::wire::snapshot(diff))
}

pub(super) fn complete(
    repo: &GitCheckout,
    tree: &GitCheckout,
    branch_name: &str,
    base: &str,
    edits: &[Edit],
    review: &serde_json::Value,
) -> Result<()> {
    no_external_filters(&repo.root)?;
    if branch(repo)? != branch_name {
        return Err(Error::Conflict);
    }
    approved_status(tree, edits, base)?;
    if edits.is_empty() {
        return Ok(());
    }
    let paths: Vec<_> = edits.iter().map(|edit| edit.path.as_str()).collect();
    if tree.commit == base {
        if reviewed(tree, base, edits)? != *review {
            return Err(Error::Conflict);
        }
        if !git(
            &tree.root,
            &["status", "--porcelain", "--untracked-files=all"],
        )?
        .is_empty()
        {
            execute(
                git_command(&tree.root)?
                    .args(["add", "-A", "--"])
                    .args(&paths),
            )?;
            execute(commit_command(&tree.root)?.args([
                "commit",
                "-m",
                "chore: configure Sakti onboarding",
            ]))?;
        }
    }
    let candidate = identify(repo, &tree.root)?;
    approved_status(&candidate, edits, base)?;
    verify_committed(&candidate, base, edits)?;
    if !git(
        &tree.root,
        &["status", "--porcelain", "--untracked-files=all"],
    )?
    .is_empty()
    {
        return Err(Error::Conflict);
    }
    // An existing user commit counts only when both the target tree and checkout match.
    let target_status = execute(
        git_command(&repo.root)?
            .args(["status", "--porcelain", "--untracked-files=all", "--"])
            .args(&paths),
    )?;
    if target_status.is_empty()
        && verify_contents(&repo.root, edits).is_ok()
        && verify_committed(repo, base, edits).is_ok()
    {
        return Ok(());
    }
    if repo.commit != base || !target_status.is_empty() {
        return Err(Error::Conflict);
    }
    git(
        &repo.root,
        &["merge", "--ff-only", "--no-edit", &candidate.commit],
    )?;
    Ok(())
}
