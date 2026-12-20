//! Sakti Host integration for `sakti_apply_patch` enforcing `PathPolicy`,
//! `FileLockMap`, `openat2` symlink non-following, and atomic persistence.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use sakti_apply_patch::{Hunk, PatchFs, apply_hunks, parse_patch};
use sakti_hashline_edit::{EditStore, Location};
use serde_json::{Value, json};

use super::{
    Result, ToolError, fs as workspace_fs,
    paths::{PathPolicy, ResolvedWriteTarget, fd_path, write_parent},
    scan,
};

/// Pre-parse a patch and resolve every source and destination path through
/// `PathPolicy` before any lock is acquired or any file is mutated.
pub(super) fn resolve_targets(
    policy: &PathPolicy,
    args: &Value,
) -> Result<Vec<ResolvedWriteTarget>> {
    let input = args["input"].as_str().ok_or("missing input")?;
    let selector = args["project"].as_str();
    let parsed = parse_patch(input).map_err(|err| ToolError::from(err.to_string()))?;
    if parsed.hunks.is_empty() {
        return Err("No files were modified.".into());
    }
    let mut targets = Vec::new();
    for hunk in &parsed.hunks {
        match hunk {
            Hunk::AddFile { path, .. } => {
                let s = path.to_str().ok_or("invalid patch path")?;
                targets.push(policy.resolve_write(s, selector)?);
            }
            Hunk::DeleteFile { path } => {
                let s = path.to_str().ok_or("invalid patch path")?;
                targets.push(policy.resolve_entry(s, selector)?);
            }
            Hunk::UpdateFile {
                path, move_path, ..
            } => {
                let src = path.to_str().ok_or("invalid patch path")?;
                targets.push(if move_path.is_some() {
                    policy.resolve_entry(src, selector)?
                } else {
                    policy.resolve_write(src, selector)?
                });
                if let Some(dest) = move_path {
                    let dst = dest.to_str().ok_or("invalid move destination path")?;
                    targets.push(policy.resolve_write(dst, selector)?);
                }
            }
        }
    }
    Ok(targets)
}

struct SaktiPatchFs<'a> {
    targets: BTreeMap<PathBuf, &'a ResolvedWriteTarget>,
}

impl<'a> SaktiPatchFs<'a> {
    fn new(hunks: &[Hunk], resolved: &'a [ResolvedWriteTarget]) -> Result<Self> {
        let mut targets = BTreeMap::new();
        let mut idx = 0;
        for hunk in hunks {
            let (src, dest) = hunk.paths();
            let src_target = resolved.get(idx).ok_or("missing locked patch target")?;
            targets.insert(src.to_path_buf(), src_target);
            idx += 1;
            if let Some(dest) = dest {
                let dest_target = resolved.get(idx).ok_or("missing locked move target")?;
                targets.insert(dest.to_path_buf(), dest_target);
                idx += 1;
            }
        }
        Ok(Self { targets })
    }

    fn target(&self, path: &Path) -> io::Result<&'a ResolvedWriteTarget> {
        self.targets
            .get(path)
            .copied()
            .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "unlocked patch target"))
    }
}

impl PatchFs for SaktiPatchFs<'_> {
    fn read_text(&self, path: &Path) -> io::Result<String> {
        let target = self.target(path)?;
        let bytes = scan::regular_bytes(&target.root, &target.resolved)
            .map_err(|err| io::Error::other(err.0.to_string()))?;
        if bytes[..bytes.len().min(8192)].contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "apply_patch requires text",
            ));
        }
        String::from_utf8(bytes)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "apply_patch requires UTF-8"))
    }

    fn write_text(&self, path: &Path, contents: &str) -> io::Result<()> {
        let target = self.target(path)?;
        workspace_fs::persist(target, contents.as_bytes())
            .map(|_| ())
            .map_err(|err| io::Error::other(err.0.to_string()))
    }

    fn delete_file(&self, path: &Path) -> io::Result<()> {
        let target = self.target(path)?;
        let (dir, leaf) = write_parent(target, false)?;
        let entry = fd_path(&dir).join(leaf);
        let meta = fs::symlink_metadata(&entry)?;
        if meta.is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "refusing to delete symlink via apply_patch",
            ));
        }
        if meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path is a directory",
            ));
        }
        fs::remove_file(entry)
    }
}

pub(super) fn execute(
    args: &Value,
    targets: &[ResolvedWriteTarget],
    edit_store: &EditStore,
) -> Result<Value> {
    let input = args["input"].as_str().ok_or("missing input")?;
    let parsed = parse_patch(input).map_err(|err| ToolError::from(err.to_string()))?;
    let sakti_fs = SaktiPatchFs::new(&parsed.hunks, targets)?;
    let outcome =
        apply_hunks(&parsed.hunks, &sakti_fs).map_err(|err| ToolError::from(err.to_string()))?;

    for target in targets {
        edit_store.invalidate(&Location::from(target.resolved.clone()));
    }

    let truncated = outcome.unified_diff.len() > scan::PAGE;
    let diff = if truncated {
        format!(
            "{}\n[diff truncated]",
            &outcome.unified_diff[..outcome.unified_diff.floor_char_boundary(scan::PAGE)]
        )
    } else {
        outcome.unified_diff
    };

    let to_strings = |paths: Vec<PathBuf>| -> Vec<String> {
        paths
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    };

    Ok(json!({
        "added": to_strings(outcome.added),
        "modified": to_strings(outcome.modified),
        "deleted": to_strings(outcome.deleted),
        "diff": diff,
        "truncated": truncated,
    }))
}
