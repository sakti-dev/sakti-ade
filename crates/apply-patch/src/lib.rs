//! Pure-Rust Codex `apply_patch` engine with pluggable filesystem boundary.
//!
//! Ported from `/tmp/codex/codex-rs/apply-patch` (`ad29dc197a`).

mod file_update;
mod parser;
mod seek_sequence;
mod streaming_parser;
mod text_file;

use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

use similar::TextDiff;
use thiserror::Error;

pub use file_update::{
    ApplyPatchFileUpdate, derive_new_contents_from_text, unified_diff_from_text,
};
pub use parser::{Hunk, ParseError, UpdateFileChunk, parse_patch};
pub use streaming_parser::StreamingPatchParser;

/// Both the raw patch text and its parsed hunks.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct ApplyPatchArgs {
    pub patch: String,
    pub hunks: Vec<Hunk>,
    pub environment_id: Option<String>,
}

#[derive(Debug, Error)]
#[error("{context}: {source}")]
pub struct IoError {
    pub context: String,
    #[source]
    pub source: io::Error,
}

impl PartialEq for IoError {
    fn eq(&self, other: &Self) -> bool {
        self.context == other.context && self.source.to_string() == other.source.to_string()
    }
}

#[derive(Debug, Error, PartialEq)]
pub enum ApplyPatchError {
    #[error(transparent)]
    ParseError(#[from] ParseError),
    #[error(transparent)]
    IoError(#[from] IoError),
    #[error("{0}")]
    ComputeReplacements(String),
    #[error("No files were modified.")]
    EmptyPatch,
}

impl From<io::Error> for ApplyPatchError {
    fn from(source: io::Error) -> Self {
        Self::IoError(IoError {
            context: "I/O error".to_string(),
            source,
        })
    }
}

/// Filesystem operations needed to apply a parsed patch.
///
/// Implementations enforce path confinement, symlink policy, and atomic writes.
pub trait PatchFs {
    /// Reads a UTF-8 text file.
    fn read_text(&self, path: &Path) -> io::Result<String>;
    /// Atomically writes `contents` to `path`, creating missing parent directories.
    fn write_text(&self, path: &Path, contents: &str) -> io::Result<()>;
    /// Deletes a regular file (must reject directories).
    fn delete_file(&self, path: &Path) -> io::Result<()>;
}

/// Summary of files modified by applying a patch.
#[derive(Debug, Default, PartialEq, Eq, Clone)]
pub struct ApplyPatchOutcome {
    pub added: Vec<PathBuf>,
    pub modified: Vec<PathBuf>,
    pub deleted: Vec<PathBuf>,
    pub unified_diff: String,
}

/// Parses and applies a patch through `fs`.
pub fn apply_patch(patch: &str, fs: &dyn PatchFs) -> Result<ApplyPatchOutcome, ApplyPatchError> {
    let parsed = parse_patch(patch)?;
    apply_hunks(&parsed.hunks, fs)
}

/// Applies already-parsed hunks through `fs`.
pub fn apply_hunks(hunks: &[Hunk], fs: &dyn PatchFs) -> Result<ApplyPatchOutcome, ApplyPatchError> {
    if hunks.is_empty() {
        return Err(ApplyPatchError::EmptyPatch);
    }

    let mut outcome = ApplyPatchOutcome::default();
    let mut diffs = Vec::new();

    for hunk in hunks {
        match hunk {
            Hunk::AddFile { path, contents } => {
                fs.write_text(path, contents).map_err(|source| {
                    ApplyPatchError::IoError(IoError {
                        context: format!("Failed to write file {}", path.display()),
                        source,
                    })
                })?;
                let diff = TextDiff::from_lines("", contents)
                    .unified_diff()
                    .context_radius(2)
                    .header("/dev/null", &path.display().to_string())
                    .to_string();
                if !diff.is_empty() {
                    diffs.push(diff);
                }
                outcome.added.push(path.clone());
            }
            Hunk::DeleteFile { path } => {
                let before = fs.read_text(path).ok();
                fs.delete_file(path).map_err(|source| {
                    ApplyPatchError::IoError(IoError {
                        context: format!("Failed to delete file {}", path.display()),
                        source,
                    })
                })?;
                if let Some(before) = before {
                    let diff = TextDiff::from_lines(before.as_str(), "")
                        .unified_diff()
                        .context_radius(2)
                        .header(&path.display().to_string(), "/dev/null")
                        .to_string();
                    if !diff.is_empty() {
                        diffs.push(diff);
                    }
                }
                outcome.deleted.push(path.clone());
            }
            Hunk::UpdateFile {
                path,
                move_path,
                chunks,
            } => {
                let path_display = path.display().to_string();
                let original = fs.read_text(path).map_err(|source| {
                    ApplyPatchError::IoError(IoError {
                        context: format!("Failed to read file to update {path_display}"),
                        source,
                    })
                })?;
                let new_contents = derive_new_contents_from_text(&path_display, &original, chunks)?;
                let target = move_path.as_deref().unwrap_or(path.as_path());
                fs.write_text(target, &new_contents).map_err(|source| {
                    ApplyPatchError::IoError(IoError {
                        context: format!("Failed to write file {}", target.display()),
                        source,
                    })
                })?;
                if let Some(dest) = move_path
                    && dest != path
                {
                    fs.delete_file(path).map_err(|source| {
                        ApplyPatchError::IoError(IoError {
                            context: format!("Failed to remove original {path_display}"),
                            source,
                        })
                    })?;
                }
                let diff = TextDiff::from_lines(&original, &new_contents)
                    .unified_diff()
                    .context_radius(2)
                    .header(&path_display, &target.display().to_string())
                    .to_string();
                if !diff.is_empty() {
                    diffs.push(diff);
                }
                outcome.modified.push(target.to_path_buf());
            }
        }
    }

    outcome.unified_diff = diffs.join("");
    Ok(outcome)
}

/// Simple root-anchored filesystem implementation for tests and standalone fixtures.
pub struct LocalFs {
    root: PathBuf,
    follow_symlinks: bool,
}

impl LocalFs {
    pub fn new(root: impl Into<PathBuf>, follow_symlinks: bool) -> Self {
        Self {
            root: root.into(),
            follow_symlinks,
        }
    }

    fn resolve(&self, path: &Path) -> io::Result<PathBuf> {
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        if !self.follow_symlinks {
            // Check every component under `self.root` (or the whole path if absolute) for symlinks.
            let check_rel = full.strip_prefix(&self.root).unwrap_or(path);
            let mut cursor = if full.starts_with(&self.root) {
                self.root.clone()
            } else {
                PathBuf::new()
            };
            for comp in check_rel.components() {
                match comp {
                    Component::CurDir => continue,
                    Component::Normal(part) => {
                        cursor.push(part);
                        match fs::symlink_metadata(&cursor) {
                            Ok(meta) if meta.is_symlink() => {
                                return Err(io::Error::new(
                                    io::ErrorKind::PermissionDenied,
                                    format!("refusing to follow symlink {}", cursor.display()),
                                ));
                            }
                            Ok(_) => {}
                            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                            Err(err) => return Err(err),
                        }
                    }
                    Component::RootDir => cursor.push(Component::RootDir.as_os_str()),
                    Component::ParentDir | Component::Prefix(_) => {
                        cursor.push(comp.as_os_str());
                    }
                }
            }
        }
        Ok(full)
    }
}

impl PatchFs for LocalFs {
    fn read_text(&self, path: &Path) -> io::Result<String> {
        let full = self.resolve(path)?;
        fs::read_to_string(full)
    }

    fn write_text(&self, path: &Path, contents: &str) -> io::Result<()> {
        let full = self.resolve(path)?;
        if let Some(parent) = full.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
            // Recheck after directory creation in no-follow mode.
            let _ = self.resolve(path)?;
        }
        if let Ok(meta) = fs::symlink_metadata(&full)
            && meta.is_dir()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path is a directory",
            ));
        }
        fs::write(full, contents)
    }

    fn delete_file(&self, path: &Path) -> io::Result<()> {
        let full = self.resolve(path)?;
        let meta = if self.follow_symlinks {
            fs::metadata(&full)?
        } else {
            fs::symlink_metadata(&full)?
        };
        if meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path is a directory",
            ));
        }
        fs::remove_file(full)
    }
}
