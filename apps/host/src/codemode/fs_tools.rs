use super::{
    Result, ToolError,
    paths::{PathPolicy, ResolvedWriteTarget, fd_path, open_object, write_parent},
    scan,
};
use serde_json::{Value, json};
use similar::TextDiff;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::CString,
    fs::{self, File},
    io::{self, Write},
    os::{fd::AsRawFd, unix::fs::PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

/// Future ApplyPatch/Hashline can share the same lock, confinement and persistence path.
pub(crate) enum EditMode {
    ExactReplace,
}

#[derive(Default)]
pub(crate) struct FileLockMap(Mutex<BTreeMap<PathBuf, Weak<AsyncMutex<()>>>>);

pub(super) struct Mutation {
    _guards: Vec<OwnedMutexGuard<()>>,
    targets: Vec<ResolvedWriteTarget>,
}

impl FileLockMap {
    pub(super) async fn acquire(
        &self,
        policy: &PathPolicy,
        name: &str,
        a: &Value,
    ) -> Result<Mutation> {
        let keys: &[&str] = match name {
            "edit" | "write" | "rm" => &["path"],
            "move" => &["from", "to"],
            _ => &[],
        };
        let targets: Vec<_> = keys
            .iter()
            .map(|k| {
                let path = a[*k].as_str().ok_or("missing path")?;
                let selector = a["project"].as_str();
                (if matches!(name, "move" | "rm") {
                    policy.resolve_entry(path, selector)
                } else {
                    policy.resolve_write(path, selector)
                })
                .map_err(ToolError::from)
            })
            .collect::<Result<_>>()?;
        let paths: BTreeSet<_> = targets.iter().map(|t| t.resolved.clone()).collect();
        let locks: Vec<_> = {
            let mut map = self.0.lock().map_err(|_| "file lock unavailable")?;
            map.retain(|_, w| w.strong_count() != 0);
            paths
                .into_iter()
                .map(|p| {
                    let weak = map.entry(p).or_default();
                    weak.upgrade().unwrap_or_else(|| {
                        let lock = Arc::new(AsyncMutex::new(()));
                        *weak = Arc::downgrade(&lock);
                        lock
                    })
                })
                .collect()
        };
        let mut guards = Vec::new();
        for l in locks {
            guards.push(l.lock_owned().await);
        }
        Ok(Mutation {
            _guards: guards,
            targets,
        })
    }
}

fn alias(a: &mut Value, legacy: &str, canonical: &str) -> Result<()> {
    let o = a.as_object_mut().ok_or("expected object")?;
    if let Some(v) = o.remove(legacy) {
        if o.contains_key(canonical) {
            return Err("duplicate alias for argument".into());
        }
        o.insert(canonical.into(), v);
    }
    Ok(())
}

pub(super) fn normalize(name: &str, mut a: Value) -> Result<Value> {
    if name == "grep" {
        alias(&mut a, "ignoreCase", "ignore_case")?;
    }
    if name == "edit" {
        alias(&mut a, "oldText", "old_text")?;
        alias(&mut a, "newText", "new_text")?;
        let o = a.as_object_mut().ok_or("expected argument object")?;
        if o.contains_key("old_text") || o.contains_key("new_text") {
            if o.contains_key("edits") {
                return Err("cannot combine edits and shorthand".into());
            }
            let old = o.remove("old_text").ok_or("missing old_text")?;
            let new = o.remove("new_text").ok_or("missing new_text")?;
            o.insert("edits".into(), json!([{"old_text":old,"new_text":new}]));
        }
        if let Some(s) = a["edits"].as_str() {
            a["edits"] = serde_json::from_str(s).map_err(|_| "edits is not valid JSON")?;
        }
        for e in a["edits"].as_array_mut().ok_or("expected edits array")? {
            alias(e, "oldText", "old_text")?;
            alias(e, "newText", "new_text")?;
        }
    }
    Ok(a)
}

fn stat(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn persist(t: &ResolvedWriteTarget, data: &[u8]) -> Result<bool> {
    let (dir, name) = write_parent(t, true)?;
    let parent = fd_path(&dir);
    let dest = parent.join(name);
    let old = stat(&dest)?;
    if old.as_ref().is_some_and(|m| !m.is_file()) {
        return Err("destination is not a regular file".into());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(&parent)?;
    if let Some(old) = &old {
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(old.permissions().mode() & 0o777))?;
    }
    tmp.write_all(data)?;
    tmp.persist(dest).map_err(|e| e.error)?;
    Ok(old.is_none())
}

fn edits(t: &ResolvedWriteTarget, a: &Value, _mode: EditMode) -> Result<Value> {
    let path = a["path"].as_str().ok_or("missing path")?;
    let source = scan::regular_bytes(&t.root, &t.resolved)?;
    let source = std::str::from_utf8(&source).map_err(|_| "edit requires UTF-8 text")?;
    if source.contains('\0') {
        return Err("edit requires text".into());
    }
    let bom = source.starts_with('\u{feff}');
    let crlf = source
        .split_once('\n')
        .is_some_and(|(l, _)| l.ends_with('\r'));
    let before = source
        .strip_prefix('\u{feff}')
        .unwrap_or(source)
        .replace("\r\n", "\n");
    let mut spans = vec![];
    for e in a["edits"].as_array().ok_or("edits must be an array")? {
        let old = e["old_text"]
            .as_str()
            .ok_or("missing old_text")?
            .replace("\r\n", "\n");
        let new = e["new_text"]
            .as_str()
            .ok_or("missing new_text")?
            .replace("\r\n", "\n");
        if old.is_empty() {
            return Err("old_text must not be empty".into());
        }
        let start = before.find(&old).ok_or("old_text not found")?;
        // Count overlapping occurrences as well as disjoint ones.
        let mut n = 1usize;
        let mut at = start + old.chars().next().expect("nonempty").len_utf8();
        while let Some(i) = before[at..].find(&old) {
            n += 1;
            at += i + old.chars().next().expect("nonempty").len_utf8();
        }
        if n != 1 {
            return Err(
                format!("old_text matched {n} times; provide more surrounding context").into(),
            );
        }
        spans.push((start, start + old.len(), new));
    }
    if spans.is_empty() {
        return Err("edits must not be empty".into());
    }
    spans.sort_by_key(|s| s.0);
    if spans.windows(2).any(|w| w[0].1 > w[1].0) {
        return Err("edits overlap".into());
    }
    let mut after = before.clone();
    for (s, e, n) in spans.iter().rev() {
        after.replace_range(*s..*e, n);
    }
    let common = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(x, y)| x == y)
        .count();
    let first = if before == after {
        0
    } else {
        before.as_bytes()[..common]
            .iter()
            .filter(|b| **b == b'\n')
            .count()
            + 1
    };
    let full_diff = TextDiff::from_lines(before.as_str(), after.as_str())
        .unified_diff()
        .context_radius(2)
        .header("before", "after")
        .to_string();
    let diff = if full_diff.len() > scan::PAGE {
        format!(
            "{}\n[diff truncated]",
            &full_diff[..full_diff.floor_char_boundary(scan::PAGE)]
        )
    } else {
        full_diff
    };
    let mut disk = String::new();
    if bom {
        disk.push('\u{feff}');
    }
    if crlf {
        disk.push_str(&after.replace('\n', "\r\n"));
    } else {
        disk.push_str(&after);
    }
    persist(t, disk.as_bytes())?;
    Ok(json!({"path":path,"diff":diff,"first_changed_line":first,"edits_applied":spans.len()}))
}

fn rename(src: (&File, &str), dst: (&File, &str), replace: bool) -> Result<()> {
    let from = CString::new(src.1).map_err(|_| "invalid file name")?;
    let to = CString::new(dst.1).map_err(|_| "invalid file name")?;
    // SAFETY: both live directory FDs and NUL-terminated basenames are retained.
    let rc = unsafe {
        libc::renameat2(
            src.0.as_raw_fd(),
            from.as_ptr(),
            dst.0.as_raw_fd(),
            to.as_ptr(),
            if replace { 0 } else { libc::RENAME_NOREPLACE },
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

// Preflight before destructive traversal. No symlink following, mount crossing,
// worktree roots or nested repository metadata. Recheck names again on removal.
fn visit(
    t: &ResolvedWriteTarget,
    path: &Path,
    delete: bool,
    budget: &mut usize,
    depth: usize,
) -> Result<()> {
    if depth > 64 || *budget == 0 {
        return Err("directory exceeds mutation budget".into());
    }
    *budget -= 1;
    let dir = open_object(&t.root, path)?;
    if !dir.metadata()?.is_dir() {
        return Err("expected directory".into());
    }
    for entry in fs::read_dir(fd_path(&dir))? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".git" {
            return Err("nested repository metadata is protected".into());
        }
        if entry.file_type()?.is_dir() {
            visit(t, &path.join(&name), delete, budget, depth + 1)?;
            if delete {
                fs::remove_dir(fd_path(&dir).join(&name))?;
            }
        } else if delete {
            fs::remove_file(fd_path(&dir).join(&name))?;
        }
    }
    Ok(())
}

pub(super) fn execute(
    policy: &PathPolicy,
    name: &str,
    a: &Value,
    state: &Mutation,
) -> Result<Value> {
    match (name, state.targets.as_slice()) {
        ("edit", [t]) => edits(t, a, EditMode::ExactReplace),
        ("write", [t]) => {
            let content = a["content"].as_str().ok_or("missing content")?;
            let created = persist(t, content.as_bytes())?;
            Ok(json!({"path":a["path"],"bytes_written":content.len(),"created":created}))
        }
        ("move", [s, t]) => {
            let (src, from) = write_parent(s, false)?;
            let (dst, to) = write_parent(t, true)?;
            if s.resolved == t.resolved {
                return Err("source equals destination".into());
            }
            if fs::symlink_metadata(fd_path(&src).join(&from))?.is_dir() {
                visit(s, &s.resolved, false, &mut 30_000, 0)?;
            }
            rename((&src, &from), (&dst, &to), a["overwrite"] == true)?;
            Ok(json!({"from":a["from"],"to":a["to"]}))
        }
        ("rm", [t]) => {
            let (dir, leaf) = write_parent(t, false)?;
            let path = fd_path(&dir).join(leaf);
            if fs::symlink_metadata(&path)?.is_dir() {
                if a["recursive"] == true {
                    visit(t, &t.resolved, false, &mut 30_000, 0)?;
                    visit(t, &t.resolved, true, &mut 30_000, 0)?;
                }
                fs::remove_dir(path)?;
            } else {
                fs::remove_file(path)?;
            }
            Ok(json!({"path":a["path"],"removed":true}))
        }
        ("read" | "ls" | "find" | "grep", []) => scan::execute(policy, name, a),
        _ => Err("unknown binding".into()),
    }
}
