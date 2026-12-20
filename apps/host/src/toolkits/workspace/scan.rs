use super::super::codemode::roles::capabilities;
use super::{
    Result, git as git_tools,
    paths::{PathPolicy, ResolvedReadTarget, fd_path, open_object},
};
use globset::{GlobBuilder, GlobMatcher};
use ignore::{
    WalkBuilder,
    gitignore::{Gitignore, GitignoreBuilder},
};
use regex::RegexBuilder;
use sakti_hashline_edit::{EditStore, Location, format_anchored_read};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const VISITS: usize = 30_000;
const MATCH_BYTES: usize = 1024 * 1024;
pub(super) const PAGE: usize = 65_536;

pub(super) fn regular_bytes(root: &Path, path: &Path) -> Result<Vec<u8>> {
    let obj = open_object(root, path)?;
    let meta = obj.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > git_tools::MAX_BLOB as u64 {
        return Err("not an inspectable regular file".into());
    }
    let mut buf = vec![];
    File::open(fd_path(&obj))?
        .take(git_tools::MAX_BLOB as u64 + 1)
        .read_to_end(&mut buf)?;
    if buf.len() > git_tools::MAX_BLOB {
        return Err("file exceeds inspection budget".into());
    }
    Ok(buf)
}

pub(super) fn read_bytes(t: &ResolvedReadTarget) -> Result<Vec<u8>> {
    match t {
        ResolvedReadTarget::ExternalPath { resolved, .. } => {
            regular_bytes(Path::new("/"), resolved)
        }
        ResolvedReadTarget::WorktreeFile { root, resolved, .. } => regular_bytes(root, resolved),
        ResolvedReadTarget::PinnedCommit {
            repo_root,
            commit,
            rel_path,
            ..
        } => git_tools::blob(repo_root, commit, rel_path),
    }
}

fn read(
    policy: &PathPolicy,
    t: &ResolvedReadTarget,
    a: &Value,
    edits: &EditStore,
) -> Result<Value> {
    let path = a["path"].as_str().ok_or("missing path")?;
    let format = a["format"].as_str();
    let data = read_bytes(t)?;
    let text = std::str::from_utf8(&data)
        .ok()
        .filter(|_| !data[..data.len().min(8192)].contains(&0));
    let Some(text) = text else {
        let mime = match Path::new(path).extension().and_then(|s| s.to_str()) {
            Some("png") => "image/png",
            Some("jpg" | "jpeg") => "image/jpeg",
            Some("pdf") => "application/pdf",
            _ => "application/octet-stream",
        };
        return Ok(json!({"path":path,"binary":true,"bytes":data.len(),"mime_hint":mime}));
    };
    let start = a["offset"].as_u64().unwrap_or(1);
    if start == 0 {
        return Err("offset starts at 1".into());
    }
    let limit = a["limit"].as_u64().unwrap_or(2000);
    let mut content = String::new();
    let mut displayed: Vec<(u32, &str)> = Vec::new();
    let mut total = 0u64;
    let mut shown = 0u64;
    let mut cut = false;
    for line in text.lines() {
        total += 1;
        if total < start {
            continue;
        }
        if cut || shown == limit || (shown != 0 && content.len() == PAGE) {
            cut = true;
            continue;
        }
        if shown > 0 {
            content.push('\n');
        }
        let n = line.floor_char_boundary((PAGE - content.len()).min(line.len()));
        let slice = &line[..n];
        content.push_str(slice);
        if n == line.len()
            && let Ok(line_no) = u32::try_from(total)
        {
            displayed.push((line_no, slice));
        }
        shown += 1;
        cut |= n < line.len();
    }
    let mut response = json!({
        "path": path,
        "content": content,
        "start_line": start,
        "end_line": start.saturating_sub(1).saturating_add(shown),
        "total_lines": total,
        "truncated": cut,
    });
    if capabilities(policy.role).allow_write_tools
        && format != Some("raw")
        && let ResolvedReadTarget::WorktreeFile { resolved, .. } = t
    {
        let canonical = Location::from(resolved.clone());
        let (tag, anchored_content) =
            format_anchored_read(path, text, &displayed, edits, &canonical);
        response["tag"] = json!(tag);
        response["anchored_content"] = json!(anchored_content);
    }
    Ok(response)
}

#[derive(Debug)]
struct Row {
    name: String,
    kind: &'static str,
    size: Option<u64>,
}

struct Walker<'a> {
    policy: &'a PathPolicy,
    root: &'a Path,
    start: &'a Path,
    external: bool,
    recursive: bool,
    visited: usize,
    rows: Vec<Row>,
    filters: Vec<Gitignore>,
}

impl Walker<'_> {
    fn allowed(&self, path: &Path) -> bool {
        !self.external || self.policy.external_allowed(path)
    }
    fn load_ignore(&mut self, dir: &Path) -> Result<()> {
        let path = dir.join(".gitignore");
        if !self.allowed(&path) {
            return Ok(());
        }
        let Ok(obj) = open_object(self.root, &path) else {
            return Ok(());
        };
        let meta = obj.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 || meta.len() > PAGE as u64 {
            return Err("invalid ignore file".into());
        }
        let mut data = String::new();
        File::open(fd_path(&obj))?
            .take(PAGE as u64 + 1)
            .read_to_string(&mut data)?;
        if data.len() > PAGE {
            return Err("ignore file exceeds budget".into());
        }
        let mut builder = GitignoreBuilder::new(dir);
        for line in data.lines() {
            builder
                .add_line(Some(path.clone()), line)
                .map_err(|_| "invalid ignore pattern")?;
        }
        self.filters
            .push(builder.build().map_err(|_| "invalid ignore patterns")?);
        Ok(())
    }

    fn walk(&mut self, dir: &Path, depth: usize) -> Result<()> {
        if depth > 64 {
            return Err("directory nesting exceeds search budget".into());
        }
        let obj = open_object(self.root, dir)?;
        if !obj.metadata()?.is_dir() {
            return Err("expected directory".into());
        }
        let old = self.filters.len();
        if self.recursive {
            self.load_ignore(dir)?;
        }
        // WalkBuilder enumerates one *pinned* directory at a time. Do not let
        // it read unchecked parent/global ignore files or recursively open named paths.
        let iter = WalkBuilder::new(fd_path(&obj).join("."))
            .standard_filters(false)
            .max_depth(Some(1))
            .follow_links(false)
            .build();
        for entry in iter {
            let e = entry.map_err(|_| "directory unavailable")?;
            if e.depth() == 0 {
                continue;
            }
            self.visited += 1;
            if self.visited > VISITS {
                return Err("search exceeds traversal budget".into());
            }
            let Some(name) = e.file_name().to_str() else {
                continue;
            };
            if name == ".git" {
                continue;
            }
            let path = dir.join(name);
            if !self.allowed(&path) {
                continue;
            }
            let Some(ty) = e.file_type() else {
                continue;
            };
            let is_dir = ty.is_dir();
            if self.recursive
                && self.filters.iter().rev().find_map(|f| {
                    let m = f.matched(&path, is_dir);
                    if m.is_none() {
                        None
                    } else {
                        Some(m.is_ignore())
                    }
                }) == Some(true)
            {
                continue;
            }
            let (kind, size) = if is_dir {
                ("dir", None)
            } else if ty.is_symlink() {
                ("symlink", None)
            } else if ty.is_file() {
                // Recheck path and type against a descriptor, never follow a replaced entry.
                let Ok(file) = open_object(self.root, &path) else {
                    continue;
                };
                let m = file.metadata()?;
                if !m.is_file() || m.nlink() != 1 {
                    continue;
                }
                ("file", Some(m.len()))
            } else {
                continue;
            };
            if !self.recursive || kind == "file" {
                self.rows.push(Row {
                    name: path
                        .strip_prefix(self.start)
                        .expect("walk descendant")
                        .to_string_lossy()
                        .into(),
                    kind,
                    size,
                });
            }
            if self.recursive && is_dir {
                self.walk(&path, depth + 1)?;
            }
        }
        self.filters.truncate(old);
        Ok(())
    }
}

fn rows(t: &ResolvedReadTarget, policy: &PathPolicy, recurse: bool) -> Result<Vec<Row>> {
    let (root, start, external) = match t {
        ResolvedReadTarget::PinnedCommit {
            repo_root,
            commit,
            rel_path,
            ..
        } => {
            return Ok(git_tools::tree(repo_root, commit, rel_path, recurse)?
                .into_iter()
                .filter(|e| e.kind != "submodule" && (!recurse || e.kind == "file"))
                .map(|e| Row {
                    name: e.name,
                    kind: e.kind,
                    size: e.size.map(|s| s as u64),
                })
                .collect());
        }
        ResolvedReadTarget::ExternalPath { resolved, .. } => {
            (Path::new("/"), resolved.as_path(), true)
        }
        ResolvedReadTarget::WorktreeFile { root, resolved, .. } => {
            (root.as_path(), resolved.as_path(), false)
        }
    };
    let mut w = Walker {
        policy,
        root,
        start,
        external,
        recursive: recurse,
        visited: 0,
        rows: vec![],
        filters: vec![],
    };
    if recurse && !external {
        let mut parents: Vec<_> = start
            .ancestors()
            .skip(1)
            .take_while(|p| p.starts_with(root))
            .collect();
        parents.reverse();
        for dir in parents {
            w.load_ignore(dir)?;
        }
    }
    w.walk(start, 0)?;
    Ok(w.rows)
}

fn child_data(t: &ResolvedReadTarget, policy: &PathPolicy, name: &str) -> Result<Vec<u8>> {
    match t {
        ResolvedReadTarget::WorktreeFile { root, resolved, .. } => {
            regular_bytes(root, &resolved.join(name))
        }
        ResolvedReadTarget::ExternalPath { resolved, .. } => {
            let p = resolved.join(name);
            if !policy.external_allowed(&p) {
                return Err("path not allowed".into());
            }
            regular_bytes(Path::new("/"), &p)
        }
        ResolvedReadTarget::PinnedCommit {
            repo_root,
            commit,
            rel_path,
            ..
        } => git_tools::blob(
            repo_root,
            commit,
            Path::new(rel_path)
                .join(name)
                .to_str()
                .ok_or("invalid path")?,
        ),
    }
}

fn pattern(s: &str) -> Result<GlobMatcher> {
    Ok(GlobBuilder::new(s)
        .literal_separator(true)
        .build()
        .map_err(|_| "invalid glob")?
        .compile_matcher())
}
fn matches(m: &GlobMatcher, s: &str, p: &str) -> bool {
    m.is_match(p)
        || (!s.contains('/')
            && Path::new(p)
                .file_name()
                .is_some_and(|n| m.is_match(Path::new(n))))
}
fn snippet(s: &str) -> String {
    s[..s.floor_char_boundary(4096.min(s.len()))].into()
}

pub(super) fn execute(
    policy: &PathPolicy,
    name: &str,
    a: &Value,
    edits: &EditStore,
) -> Result<Value> {
    let path = a["path"].as_str().unwrap_or(".");
    let t = policy.resolve_read(path, a["project"].as_str())?;
    if name == "read" {
        return read(policy, &t, a, edits);
    }
    let single = name == "grep"
        && match &t {
            ResolvedReadTarget::WorktreeFile { root, resolved, .. } => {
                open_object(root, resolved)?.metadata()?.is_file()
            }
            ResolvedReadTarget::ExternalPath { resolved, .. } => {
                open_object(Path::new("/"), resolved)?.metadata()?.is_file()
            }
            ResolvedReadTarget::PinnedCommit {
                repo_root,
                commit,
                rel_path,
                ..
            } => git_tools::is_file(repo_root, commit, rel_path)?,
        };
    let mut items = if single {
        vec![Row {
            name: PathBuf::from(path)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
            kind: "file",
            size: None,
        }]
    } else {
        rows(&t, policy, name != "ls")?
    };
    items.sort_by(|a, b| a.name.cmp(&b.name));
    if name == "ls" {
        let limit = a["limit"].as_u64().unwrap_or(500) as usize;
        let truncated = items.len() > limit;
        let entries = items
            .into_iter()
            .take(limit)
            .map(|e| {
                let mut v = json!({"name":e.name,"kind":e.kind});
                if let Some(size) = e.size {
                    v["size"] = json!(size);
                }
                v
            })
            .collect::<Vec<_>>();
        return Ok(json!({"entries":entries,"truncated":truncated}));
    }
    if name == "find" {
        let s = a["pattern"].as_str().ok_or("missing pattern")?;
        let glob = pattern(s)?;
        let limit = a["limit"].as_u64().unwrap_or(1000) as usize;
        let mut files: Vec<_> = items
            .into_iter()
            .filter(|e| matches(&glob, s, &e.name))
            .map(|e| e.name)
            .collect();
        let truncated = files.len() > limit;
        files.truncate(limit);
        return Ok(json!({"files":files,"truncated":truncated}));
    }
    let p = a["pattern"].as_str().ok_or("missing pattern")?;
    let p = if a["literal"] == true {
        regex::escape(p)
    } else {
        p.into()
    };
    let re = RegexBuilder::new(&p)
        .case_insensitive(a["ignore_case"] == true)
        .build()
        .map_err(|_| "invalid regular expression")?;
    let g = a["glob"]
        .as_str()
        .map(|s| pattern(s).map(|m| (s, m)))
        .transpose()?;
    let limit = a["limit"].as_u64().unwrap_or(100) as usize;
    let ctx = a["context"].as_u64().unwrap_or(0).min(10) as usize;
    let mut hits = Vec::new();
    let mut truncated = false;
    let mut used = 0;
    let mut inspected = 0;
    'files: for item in items {
        if g.as_ref().is_some_and(|(s, m)| !matches(m, s, &item.name)) {
            continue;
        }
        if item.size.is_some_and(|s| s > git_tools::MAX_BLOB as u64) {
            truncated = true;
            continue;
        }
        let data = if single {
            read_bytes(&t)?
        } else {
            child_data(&t, policy, &item.name)?
        };
        inspected += data.len();
        if inspected > 128 * 1024 * 1024 {
            truncated = true;
            break;
        }
        if data[..data.len().min(8192)].contains(&0) {
            continue;
        }
        let Ok(text) = std::str::from_utf8(&data) else {
            continue;
        };
        let mut preceding = std::collections::VecDeque::new();
        let mut iter = text.lines();
        let mut line_no = 0;
        while let Some(line) = iter.next() {
            line_no += 1;
            if re.is_match(line) {
                if hits.len() >= limit || used >= MATCH_BYTES {
                    truncated = true;
                    break 'files;
                }
                let mut row = json!({"path":item.name,"line":line_no,"text":snippet(line)});
                if ctx != 0 {
                    row["before"] = json!(preceding);
                    row["after"] = json!(iter.clone().take(ctx).map(snippet).collect::<Vec<_>>());
                }
                used += row.to_string().len();
                hits.push(row);
            }
            if ctx > 0 {
                preceding.push_back(snippet(line));
                if preceding.len() > ctx {
                    preceding.pop_front();
                }
            }
        }
    }
    Ok(json!({"matches":hits,"total_shown":hits.len(),"truncated":truncated}))
}
