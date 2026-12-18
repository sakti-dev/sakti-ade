use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use sakti_protocol::InstallSkill;
use skill::{
    SkillManager,
    agents::AgentRegistry,
    skills::parse_skill_md,
    types::{AgentConfig, AgentId, InstallMode, InstallOptions, InstallScope},
};
use tempfile::TempDir;
use tokio::process::Command;

use super::{Error, blocking};
use crate::harnesses::ProcessTree;

const MAX_ENTRIES: usize = 10_000;
const MAX_DEPTH: usize = 32;
const MAX_SKILL_BYTES: u64 = 16 * 1024 * 1024;
const MAX_INSTRUCTIONS: u64 = 256 * 1024;

#[derive(Clone)]
pub(super) struct SkillKey {
    pub(super) source: String,
    pub(super) slug: String,
}

impl SkillKey {
    pub(super) fn parse(request: &InstallSkill) -> Result<Self, Error> {
        let (owner, repo) = request
            .source
            .split_once('/')
            .ok_or(Error::InvalidRequest)?;
        if !valid_repository(owner, repo)
            || !component(&request.slug, 128, b"-_.")
            || request.slug.eq_ignore_ascii_case(".git")
        {
            return Err(Error::InvalidRequest);
        }
        Ok(Self {
            source: request.source.to_ascii_lowercase(),
            slug: request.slug.clone(),
        })
    }
}

pub(super) fn valid_repository(owner: &str, repo: &str) -> bool {
    component(owner, 39, b"-") && component(repo, 100, b"-_.") && !repo.eq_ignore_ascii_case(".git")
}

fn component(value: &str, max: usize, punctuation: &[u8]) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value.bytes().any(|c| c.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || punctuation.contains(&c))
}

pub(super) fn staging(root: &Path) -> Result<TempDir, Error> {
    let parent = root.join("skills");
    match fs::create_dir(&parent) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err(Error::Unavailable),
    }
    if !fs::symlink_metadata(&parent).is_ok_and(|meta| meta.is_dir()) {
        return Err(Error::Unavailable);
    }
    tempfile::Builder::new()
        .prefix(".install-")
        .tempdir_in(parent)
        .map_err(|_| Error::Unavailable)
}

pub(super) async fn checkout(stage: &TempDir, key: &SkillKey) -> Result<PathBuf, Error> {
    let source = format!("https://github.com/{}.git", key.source);
    let checkout = stage.path().join("checkout");
    let path = env::var_os("PATH").ok_or(Error::Download)?;
    let git = env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("git"))
        .find(|path| path.is_file())
        .ok_or(Error::Download)?;
    let mut command = Command::new(git);
    command
        .env_clear()
        .env("PATH", path)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "https")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "clone",
            "--depth=1",
            "--no-tags",
            "--no-recurse-submodules",
            "--template=",
            "--",
        ])
        .arg(source)
        .arg(&checkout)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut process = ProcessTree::spawn(command).map_err(|_| Error::Download)?;
    let result = tokio::time::timeout(Duration::from_secs(60), process.child.wait()).await;
    process.reap().await.map_err(|_| Error::Download)?;
    if !matches!(result, Ok(Ok(status)) if status.success()) {
        return Err(Error::Download);
    }
    Ok(checkout)
}

pub(super) async fn copy_selected(
    stage: &TempDir,
    checkout: &Path,
    key: &SkillKey,
) -> Result<(PathBuf, String), Error> {
    let source = checkout.to_path_buf();
    let candidates = blocking(move || {
        let mut candidates = Vec::new();
        let mut bytes = 0_u64;
        visit(&source, |entry, meta| {
            if meta.is_file() && entry.file_name().is_some_and(|name| name == "SKILL.md") {
                bytes = bytes.saturating_add(meta.len());
                if meta.len() > MAX_INSTRUCTIONS || bytes > MAX_SKILL_BYTES {
                    return Err(Error::UnsafeFiles);
                }
                candidates.push(entry.to_path_buf());
            }
            Ok(())
        })?;
        Ok(candidates)
    })
    .await?;
    let mut selected = None;
    for candidate in candidates {
        let parsed = parse_skill_md(&candidate, true)
            .await
            .map_err(|_| Error::UnsafeFiles)?;
        let Some(skill) = parsed else { continue };
        if (skill.name == key.slug || skill::sanitize::sanitize_name(&skill.name) == key.slug)
            && selected.replace(skill).is_some()
        {
            return Err(Error::Ambiguous);
        }
    }
    let skill = selected.ok_or(Error::NotFound)?;
    let source = skill.path.clone();
    blocking(move || validate_tree(&source)).await?;

    let agent = AgentId::new("sakti");
    let mut agents = AgentRegistry::empty();
    agents.register(AgentConfig {
        name: agent.clone(),
        display_name: "Sakti".into(),
        skills_dir: "content".into(),
        global_skills_dir: None,
        detect_paths: Vec::new(),
        show_in_universal_list: false,
    });
    let installed = SkillManager::builder()
        .agents(agents)
        .build()
        .install_skill(
            &skill,
            &agent,
            &InstallOptions {
                scope: InstallScope::Project,
                mode: InstallMode::Copy,
                cwd: Some(stage.path().to_owned()),
            },
        )
        .await
        .map_err(|_| Error::Unavailable)?;
    if !installed.path.starts_with(stage.path().join("content")) {
        return Err(Error::UnsafeFiles);
    }
    Ok((installed.path, skill.name))
}

fn visit(
    root: &Path,
    mut inspect: impl FnMut(&Path, &fs::Metadata) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut dirs = vec![(root.to_owned(), 0)];
    let mut visited = 0;
    while let Some((directory, depth)) = dirs.pop() {
        if depth > MAX_DEPTH {
            return Err(Error::UnsafeFiles);
        }
        for entry in fs::read_dir(directory).map_err(|_| Error::UnsafeFiles)? {
            let entry = entry.map_err(|_| Error::UnsafeFiles)?;
            if entry.file_name() == ".git" {
                continue;
            }
            visited += 1;
            if visited > MAX_ENTRIES {
                return Err(Error::UnsafeFiles);
            }
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(|_| Error::UnsafeFiles)?;
            inspect(&path, &meta)?;
            if meta.is_dir() {
                dirs.push((path, depth + 1));
            }
        }
    }
    Ok(())
}

fn validate_tree(root: &Path) -> Result<(), Error> {
    let mut bytes = 0_u64;
    visit(root, |_, meta| {
        if meta.is_dir() {
            return Ok(());
        }
        bytes = bytes.saturating_add(meta.len());
        if !meta.is_file() || bytes > MAX_SKILL_BYTES {
            return Err(Error::UnsafeFiles);
        }
        Ok(())
    })
}
