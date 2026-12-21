use super::super::codemode::roles::{CodemodeRole, capabilities};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::CString,
    fs::{self, File},
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::MetadataExt,
    },
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Clone)]
pub(crate) struct ProjectMount {
    pub project_id: String,
    pub name: String,
    pub worktree_root: PathBuf,
    pub pinned_commit: Option<String>,
}

#[derive(Clone)]
pub(crate) struct PathPolicy {
    pub role: CodemodeRole,
    pub host_data_dir: PathBuf,
    pub home_dir: Option<PathBuf>,
    pub projects: Vec<ProjectMount>,
    pub other_registered_project_roots: Vec<PathBuf>,
    pub allowed_external_roots: Option<Vec<PathBuf>>,
}

// These are the only mount fields allowed in the Bash model view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct BashWorkdir {
    pub cwd: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BashWorkdirs {
    pub default_cwd: Option<String>,
    pub choices: Vec<BashWorkdir>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Choice {
    project_id: String,
    name: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub(crate) enum PathError {
    ProjectRequired {
        candidates: Vec<Choice>,
    },
    AmbiguousProject {
        candidates: Vec<Choice>,
    },
    UnknownProject {
        candidates: Vec<Choice>,
    },
    BashCwd {
        message: &'static str,
        choices: Vec<BashWorkdir>,
        #[serde(skip_serializing_if = "Option::is_none")]
        retry: Option<String>,
    },
    Denied,
    Unavailable,
}

impl From<PathError> for super::ToolError {
    fn from(error: PathError) -> Self {
        let mut details = serde_json::to_value(&error).expect("serializable path error");
        if let PathError::BashCwd {
            message,
            choices,
            retry,
        } = error
        {
            let mut guidance = message.to_owned();
            for choice in choices.iter().take(24) {
                guidance.push_str(&format!("\n- {} — {}", choice.cwd, choice.label));
            }
            if let Some(retry) = retry {
                guidance.push_str(&format!("\nTry: {retry}"));
            }
            details["message"] = guidance.into();
        }
        Self(details)
    }
}

#[derive(Debug)]
pub(crate) enum ResolvedReadTarget {
    WorktreeFile {
        project_id: Option<String>,
        root: PathBuf,
        resolved: PathBuf,
        display_path: String,
    },
    PinnedCommit {
        project_id: String,
        repo_root: PathBuf,
        commit: String,
        rel_path: String,
    },
    ExternalPath {
        resolved: PathBuf,
        display_path: String,
    },
}

#[derive(Debug)]
pub(crate) struct ResolvedWriteTarget {
    pub project_id: String,
    pub root: PathBuf,
    pub resolved: PathBuf,
    pub rel_path: String,
}

pub(crate) fn relative(path: &Path) -> Result<PathBuf, PathError> {
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) if name != ".git" && !name.as_encoded_bytes().contains(&0) => {
                clean.push(name)
            }
            Component::CurDir => (),
            _ => return Err(PathError::Denied),
        }
    }
    Ok(clean)
}

// Resolve in-tree symlinks, including an existing ancestor of a new file.
// A dangling symlink is an error, not a not-yet-created directory.
fn canonical_leaf(path: &Path) -> Result<PathBuf, PathError> {
    let mut ancestor = path;
    let mut missing = Vec::new();
    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => {
                let mut canonical =
                    fs::canonicalize(ancestor).map_err(|_| PathError::Unavailable)?;
                canonical.extend(missing.into_iter().rev());
                return Ok(canonical);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                missing.push(ancestor.file_name().ok_or(PathError::Denied)?);
                ancestor = ancestor.parent().ok_or(PathError::Denied)?;
            }
            Err(_) => return Err(PathError::Unavailable),
        }
    }
}

pub(super) fn full_oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

// A name is a label, never an identity, path component or piece of JavaScript.
// Drop path-shaped labels altogether (merely replacing '/' still leaks the path).
fn bash_label(name: &str) -> String {
    let mut label = String::new();
    if !name.contains(['/', '\\']) && !name.chars().any(char::is_control) {
        let mut space = false;
        for c in name.chars() {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                if label.len() + usize::from(space) + c.len_utf8() > 64 {
                    break;
                }
                if space {
                    label.push(' ');
                }
                label.push(c);
                space = false;
            } else {
                space = !label.is_empty();
            }
        }
    }
    if label.is_empty() {
        "Worktree".into()
    } else {
        label
    }
}

fn bash_root(mount: &ProjectMount) -> Option<File> {
    let root = &mount.worktree_root;
    if mount.pinned_commit.is_some()
        || !root.is_absolute()
        || root.parent().is_none()
        || relative(root.strip_prefix("/").ok()?).is_err()
    {
        return None;
    }
    open_object(root, root).ok()
}

// Include the directory incarnation, not just the Project ID, display name,
// sorted position, or path. Deleting a grant must not renumber the survivors;
// re-creating a checkout at the same path must invalidate its old spelling.
fn bash_alias(mount: &ProjectMount, root: &File) -> Option<String> {
    let meta = root.metadata().ok()?;
    if !meta.is_dir() {
        return None;
    }
    let birth = meta.created().ok()?.duration_since(UNIX_EPOCH).ok()?;
    let mut digest = Sha256::new();
    digest.update(b"sakti:bash-worktree:v1");
    for bytes in [
        mount.project_id.as_bytes(),
        mount.worktree_root.as_os_str().as_encoded_bytes(),
    ] {
        digest.update((bytes.len() as u64).to_be_bytes());
        digest.update(bytes);
    }
    digest.update(meta.dev().to_be_bytes());
    digest.update(meta.ino().to_be_bytes());
    digest.update(birth.as_secs().to_be_bytes());
    digest.update(birth.subsec_nanos().to_be_bytes());
    let hash = format!("{:x}", digest.finalize());
    Some(format!("/workspace/wt-{}", &hash[..24]))
}

impl ProjectMount {
    // Check the actual opened root, not a new lookup of its pathname. This
    // closes the resolver-to-launcher acquisition gap for an explicit alias.
    pub(crate) fn matches_bash_cwd_pin(&self, alias_root: &str, root_fd: &File) -> bool {
        bash_alias(self, root_fd).as_deref() == Some(alias_root)
    }
}

type BashMount<'a> = (&'a ProjectMount, BashWorkdir);

impl PathPolicy {
    fn bash_mounts(&self) -> Vec<BashMount<'_>> {
        let mut by_cwd = BTreeMap::new();
        if capabilities(self.role).allow_bash {
            for mount in &self.projects {
                if let Some(cwd) = bash_root(mount).and_then(|f| bash_alias(mount, &f)) {
                    // An ambiguous identity is not an offered alias.
                    by_cwd
                        .entry(cwd)
                        .and_modify(|m| *m = None)
                        .or_insert(Some(mount));
                }
            }
        }
        by_cwd
            .into_iter()
            .filter_map(|(cwd, mount)| {
                let mount = mount?;
                let choice = BashWorkdir {
                    cwd,
                    label: bash_label(&mount.name),
                };
                Some((mount, choice))
            })
            .collect()
    }

    fn bash_default<'a>(&self, mounts: &'a [BashMount<'_>]) -> Option<&'a BashWorkdir> {
        // A temporarily unavailable mount in a multi-worktree grant must not
        // silently turn a formerly ambiguous relative path into a default.
        match mounts {
            [(_, choice)] if self.projects.len() == 1 => Some(choice),
            _ => None,
        }
    }

    pub(crate) fn bash_workdirs(&self) -> BashWorkdirs {
        let mounts = self.bash_mounts();
        BashWorkdirs {
            default_cwd: self.bash_default(&mounts).map(|c| c.cwd.clone()),
            choices: mounts.into_iter().map(|(_, c)| c).collect(),
        }
    }

    // Refresh even on failure: a mount may have changed while we checked it.
    pub(crate) fn bash_cwd_error(&self, attempted: Option<&str>) -> PathError {
        let mounts = self.bash_mounts();
        let (message, retry) = if mounts.is_empty() {
            ("No usable Bash worktree is granted.", None)
        } else if self.bash_default(&mounts).is_some() {
            (
                "Omit cwd for the default root or use an existing relative directory. Use relative paths inside command and pipe.",
                Some(r#"await bash({ command: "npm run test" })"#.into()),
            )
        } else {
            // Suggest the matching *virtual* choice for a physical checkout.
            // This is feedback only: never use this guess to dispatch.
            let likely = attempted
                .filter(|s| Path::new(s).is_absolute())
                .and_then(|s| {
                    mounts
                        .iter()
                        .filter(|(m, _)| Path::new(s).starts_with(&m.worktree_root))
                        .max_by_key(|(m, _)| m.worktree_root.components().count())
                });
            let choice = &likely.unwrap_or(&mounts[0]).1;
            (
                "Choose the relevant offered cwd; the example is one choice, not a default. Use relative paths inside command and pipe.",
                Some(format!(
                    r#"await bash({{ cwd: "{}", command: "npm run test" }})"#,
                    choice.cwd
                )),
            )
        };
        PathError::BashCwd {
            message,
            choices: mounts.into_iter().map(|(_, c)| c).collect(),
            retry,
        }
    }

    pub(crate) fn resolve_bash_cwd(
        &self,
        cwd: Option<&str>,
    ) -> Result<(&ProjectMount, PathBuf), PathError> {
        let mounts = self.bash_mounts();
        let invalid = || self.bash_cwd_error(cwd);
        let (selected, suffix) = match cwd {
            Some(input) if input.starts_with('/') => {
                let virtual_path = input.strip_prefix("/workspace/").ok_or_else(invalid)?;
                let (alias, suffix) = virtual_path.split_once('/').unwrap_or((virtual_path, ""));
                let selected = mounts
                    .iter()
                    .find(|(_, c)| c.cwd.strip_prefix("/workspace/") == Some(alias))
                    .ok_or_else(invalid)?;
                (selected, suffix)
            }
            Some("") => return Err(invalid()),
            _ if self.bash_default(&mounts).is_some() => (&mounts[0], cwd.unwrap_or("")),
            _ => return Err(invalid()),
        };
        let (mount, choice) = selected;
        let rel = relative(Path::new(suffix)).map_err(|_| invalid())?;
        // Same root FD is used for identity validation and openat2(BENEATH |
        // NO_SYMLINKS | NO_XDEV). The returned path is Host-only; the runner
        // still pins and checks root AND directory identity for the launch.
        let root = bash_root(mount).ok_or_else(invalid)?;
        if !mount.matches_bash_cwd_pin(&choice.cwd, &root) || pin(&root, &rel, true, true).is_err()
        {
            return Err(invalid());
        }
        Ok((*mount, mount.worktree_root.join(rel)))
    }

    pub(crate) fn project(&self, selector: Option<&str>) -> Result<&ProjectMount, PathError> {
        let choices = |projects: &[&ProjectMount]| {
            projects
                .iter()
                .map(|p| Choice {
                    project_id: p.project_id.clone(),
                    name: p.name.clone(),
                })
                .collect()
        };
        let all: Vec<_> = self.projects.iter().collect();
        let Some(s) = selector else {
            return match self.projects.as_slice() {
                [one] => Ok(one),
                _ => Err(PathError::ProjectRequired {
                    candidates: choices(&all),
                }),
            };
        };
        if let Some(p) = self.projects.iter().find(|p| p.project_id == s) {
            return Ok(p);
        }
        let found: Vec<_> = all.iter().copied().filter(|p| p.name == s).collect();
        match found.as_slice() {
            [one] => Ok(*one),
            [] => Err(PathError::UnknownProject {
                candidates: choices(&all),
            }),
            _ => Err(PathError::AmbiguousProject {
                candidates: choices(&found),
            }),
        }
    }

    // Enforce per entry, not just once on the starting directory of a search.
    pub(super) fn external_allowed(&self, path: &Path) -> bool {
        const DENY: &[&str] = &["/proc", "/sys", "/dev", "/etc/shadow", "/etc/gshadow"];
        const PRIVATE: &[&str] = &[
            ".ssh",
            ".gnupg",
            ".aws",
            ".config/gh",
            ".kube",
            ".netrc",
            ".npmrc",
            ".pypirc",
            ".cargo/credentials",
            ".cargo/credentials.toml",
            ".docker/config.json",
        ];
        if !capabilities(self.role).allow_external_read_paths
            || !path.is_absolute()
            || path.components().any(|c| c.as_os_str() == ".git")
            || DENY.iter().any(|d| path.starts_with(d))
        {
            return false;
        }
        let within = |candidate: &Path| {
            path.starts_with(candidate)
                || canonical_leaf(candidate).map_or(true, |p| path.starts_with(p))
        };
        if within(&self.host_data_dir)
            || self
                .other_registered_project_roots
                .iter()
                .any(|root| within(root))
        {
            return false;
        }
        // Without a trusted HOME, do not guess which credential paths are safe.
        let host_home = std::env::var_os("HOME").map(PathBuf::from);
        let Some(home) = self
            .home_dir
            .as_ref()
            .or(host_home.as_ref())
            .filter(|p| p.is_absolute())
        else {
            return false;
        };
        if PRIVATE.iter().any(|s| within(&home.join(s))) {
            return false;
        }
        match &self.allowed_external_roots {
            None => self.role != CodemodeRole::SubagentExplore,
            Some(roots) => roots
                .iter()
                .any(|r| fs::canonicalize(r).is_ok_and(|p| p == *r && path.starts_with(r))),
        }
    }

    pub(crate) fn resolve_read(
        &self,
        input: &str,
        selector: Option<&str>,
    ) -> Result<ResolvedReadTarget, PathError> {
        let caps = capabilities(self.role);
        if !caps.allow_read_tools {
            return Err(PathError::Denied);
        }
        let path = Path::new(input);
        if path.is_absolute() {
            if selector.is_some()
                || !caps.allow_external_read_paths
                || path.components().any(|c| c == Component::ParentDir)
                || !self.external_allowed(path)
            {
                return Err(PathError::Denied);
            }
            let resolved = canonical_leaf(path)?;
            if !self.external_allowed(&resolved) {
                return Err(PathError::Denied);
            }
            return Ok(ResolvedReadTarget::ExternalPath {
                resolved,
                display_path: input.into(),
            });
        }
        let rel = relative(path)?;
        let project = self.project(selector)?;
        let root = project.worktree_root.clone();
        if caps.commit_pinned_only {
            let commit = project
                .pinned_commit
                .as_deref()
                .filter(|c| full_oid(c))
                .ok_or(PathError::Denied)?;
            return Ok(ResolvedReadTarget::PinnedCommit {
                project_id: project.project_id.clone(),
                repo_root: root,
                commit: commit.into(),
                rel_path: rel.to_str().ok_or(PathError::Denied)?.into(),
            });
        }
        let resolved = canonical_leaf(&root.join(rel))?;
        relative(
            resolved
                .strip_prefix(&root)
                .map_err(|_| PathError::Denied)?,
        )?;
        Ok(ResolvedReadTarget::WorktreeFile {
            project_id: Some(project.project_id.clone()),
            root,
            resolved,
            display_path: input.into(),
        })
    }

    pub(crate) fn resolve_write(
        &self,
        input: &str,
        selector: Option<&str>,
    ) -> Result<ResolvedWriteTarget, PathError> {
        if !capabilities(self.role).allow_write_tools {
            return Err(PathError::Denied);
        }
        let rel = relative(Path::new(input))?;
        let project = self.project(selector)?;
        let root = project.worktree_root.clone();
        let resolved = canonical_leaf(&root.join(rel))?;
        let rel = relative(
            resolved
                .strip_prefix(&root)
                .map_err(|_| PathError::Denied)?,
        )?;
        if rel.as_os_str().is_empty() {
            return Err(PathError::Denied);
        }
        Ok(ResolvedWriteTarget {
            project_id: project.project_id.clone(),
            root,
            resolved,
            rel_path: rel.to_str().ok_or(PathError::Denied)?.into(),
        })
    }
    // Move/remove operate on the directory entry, not the target of its final
    // symlink. Still validate the complete original grant before opening its parent.
    pub(super) fn resolve_entry(
        &self,
        input: &str,
        selector: Option<&str>,
    ) -> Result<ResolvedWriteTarget, PathError> {
        let mut target = self.resolve_write(input, selector)?;
        let lexical = relative(Path::new(input))?;
        let name = lexical.file_name().ok_or(PathError::Denied)?;
        let parent = canonical_leaf(&target.root.join(lexical.parent().ok_or(PathError::Denied)?))?;
        let actual = parent.join(name);
        let rel = relative(
            actual
                .strip_prefix(&target.root)
                .map_err(|_| PathError::Denied)?,
        )?;
        target.rel_path = rel.to_str().ok_or(PathError::Denied)?.into();
        target.resolved = actual;
        Ok(target)
    }
}

// Linux only: object acquisition must not trust the name just canonicalized.
// Open under a granted root; once opened, address only the pinned inode.
// A changed symlink/magic link/mount fails closed.
fn pin(dir: &File, rel: &Path, directory: bool, same_mount: bool) -> io::Result<File> {
    #[repr(C)]
    struct How {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    let name = if rel.as_os_str().is_empty() {
        Path::new(".")
    } else {
        rel
    };
    let name = CString::new(name.as_os_str().as_encoded_bytes())?;
    let flags = libc::O_PATH | libc::O_CLOEXEC | if directory { libc::O_DIRECTORY } else { 0 };
    let how = How {
        flags: flags as u64,
        mode: 0,
        resolve: 0x08 | 0x04 | 0x02 | u64::from(same_mount),
    };
    // SAFETY: live FD and NUL-terminated path; open_how v0 is initialized.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            dir.as_raw_fd(),
            name.as_ptr(),
            &raw const how,
            size_of::<How>(),
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a successful openat2 returns a fresh owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd as i32) })
}

pub(super) fn fd_path(f: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", f.as_raw_fd()))
}

pub(super) fn open_object(root: &Path, path: &Path) -> io::Result<File> {
    let invalid = || io::Error::other("invalid root");
    let slash = File::open("/")?;
    let root_fd = pin(
        &slash,
        root.strip_prefix("/").map_err(|_| invalid())?,
        true,
        false,
    )?;
    let rel = path.strip_prefix(root).map_err(|_| invalid())?;
    pin(&root_fd, rel, false, root != Path::new("/"))
}

pub(super) fn write_parent(t: &ResolvedWriteTarget, create: bool) -> io::Result<(File, String)> {
    let mut dir = open_object(&t.root, &t.root)?;
    let path = Path::new(&t.rel_path);
    for c in path
        .parent()
        .ok_or_else(|| io::Error::other("missing parent"))?
        .components()
    {
        let part = Path::new(c.as_os_str());
        match pin(&dir, part, true, true) {
            Ok(next) => dir = next,
            Err(e) if create && e.kind() == io::ErrorKind::NotFound => {
                match fs::create_dir(fd_path(&dir).join(part)) {
                    Ok(()) => (),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                    Err(e) => return Err(e),
                }
                dir = pin(&dir, part, true, true)?;
            }
            Err(e) => return Err(e),
        }
    }
    Ok((
        dir,
        path.file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| io::Error::other("invalid name"))?
            .into(),
    ))
}

#[cfg(test)]
#[path = "paths_bash_tests.rs"]
mod bash_tests;
