use super::super::codemode::roles::{CodemodeRole, capabilities};
use serde::Serialize;
use std::{
    ffi::CString,
    fs::{self, File},
    io,
    os::fd::{AsRawFd, FromRawFd},
    path::{Component, Path, PathBuf},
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

#[derive(Debug, Serialize)]
pub(crate) struct Choice {
    project_id: String,
    name: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub(crate) enum PathError {
    ProjectRequired { candidates: Vec<Choice> },
    AmbiguousProject { candidates: Vec<Choice> },
    UnknownProject { candidates: Vec<Choice> },
    Denied,
    Unavailable,
}

impl From<PathError> for super::ToolError {
    fn from(error: PathError) -> Self {
        Self(serde_json::to_value(error).expect("serializable path error"))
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

impl PathPolicy {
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
