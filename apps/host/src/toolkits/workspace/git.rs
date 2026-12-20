//! Internal pinned-commit Git object readers used by Verify and CodeDB
//! snapshots. Agent-facing `git.*` tools have been replaced by the read-only
//! Git view inside sandboxed `bash` and Verify's pinned `verify.{commit,diff}`.

use super::{
    Result,
    paths::{full_oid, relative},
};
use crate::projects::git;
use std::{
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

pub(super) const MAX_BLOB: usize = 32 * 1024 * 1024;
const INVENTORY: usize = 16 * 1024 * 1024;

fn cmd(root: &Path) -> Result<Command> {
    let mut c = git::command().map_err(|_| "trusted Git unavailable")?;
    c.current_dir(root).args([
        "--literal-pathspecs",
        "-c",
        "core.quotePath=false",
        "-c",
        "diff.renames=false",
        "-c",
        "log.showSignature=false",
    ]);
    Ok(c)
}

fn bytes(c: &mut Command, limit: usize) -> Result<Vec<u8>> {
    git::run(
        c,
        &[],
        limit,
        false,
        Instant::now() + Duration::from_secs(12),
    )
    .map_err(|_| "Git operation unavailable or exceeds inspection budget".into())
}

fn query(root: &Path, args: &[&str], limit: usize) -> Result<Vec<u8>> {
    bytes(cmd(root)?.args(args), limit)
}

#[derive(Debug)]
pub(crate) struct Entry {
    pub name: String,
    pub kind: &'static str,
    pub size: Option<usize>,
    oid: String,
}

fn parse_tree(data: &[u8]) -> Result<Vec<Entry>> {
    data.split(|b| *b == 0)
        .filter(|r| !r.is_empty())
        .map(|row| {
            let tab = row
                .iter()
                .position(|b| *b == b'\t')
                .ok_or("invalid tree row")?;
            let meta = std::str::from_utf8(&row[..tab]).map_err(|_| "invalid tree metadata")?;
            let mut meta = meta.split_whitespace();
            let mode = meta.next().ok_or("missing mode")?;
            let _ty = meta.next();
            let oid = meta
                .next()
                .filter(|s| full_oid(s))
                .ok_or("invalid tree OID")?
                .into();
            let size = meta.next().and_then(|s| s.parse().ok());
            let name = std::str::from_utf8(&row[tab + 1..])
                .map_err(|_| "non-UTF-8 tree name")?
                .to_owned();
            relative(Path::new(&name))?;
            let kind = match mode {
                "100644" | "100755" => "file",
                "040000" => "dir",
                "120000" => "symlink",
                _ => "submodule",
            };
            Ok(Entry {
                name,
                kind,
                size,
                oid,
            })
        })
        .collect()
}

pub(crate) fn tree(root: &Path, pin: &str, rel: &str, recursive: bool) -> Result<Vec<Entry>> {
    if !full_oid(pin) {
        return Err("invalid review pin".into());
    }
    let object = if rel.is_empty() {
        pin.to_owned()
    } else {
        format!("{pin}:{rel}")
    };
    let mut args = vec!["ls-tree", "-l", "-z"];
    if recursive {
        args.push("-r");
    }
    args.extend([&object, "--"]);
    parse_tree(&query(root, &args, INVENTORY)?)
}

pub(super) fn blob(root: &Path, pin: &str, rel: &str) -> Result<Vec<u8>> {
    if !full_oid(pin) || rel.is_empty() {
        return Err("expected a pinned file".into());
    }
    let entries = parse_tree(&query(
        root,
        &["ls-tree", "-l", "-z", pin, "--", rel],
        8192,
    )?)?;
    let [e] = entries.as_slice() else {
        return Err("file not present at review pin".into());
    };
    if e.name != rel || e.kind != "file" || e.size.is_none_or(|s| s > MAX_BLOB) {
        return Err("not an inspectable pinned blob".into());
    }
    query(root, &["cat-file", "blob", &e.oid], MAX_BLOB)
}

/// Read a bounded batch of regular files selected from an immutable Git tree.
pub(crate) fn blobs(
    root: &Path,
    entries: &[Entry],
    max_bytes: usize,
    deadline: Instant,
) -> Result<Vec<Vec<u8>>> {
    let mut request = Vec::new();
    let mut limit = 0;
    for entry in entries {
        let size = entry.size.ok_or("missing pinned blob size")?;
        if entry.kind != "file" || !full_oid(&entry.oid) || size > MAX_BLOB {
            return Err("not an inspectable pinned blob".into());
        }
        limit += size + 100;
        if limit > max_bytes {
            return Err("pinned blob batch exceeds its budget".into());
        }
        request.extend_from_slice(entry.oid.as_bytes());
        request.push(b'\n');
    }
    let response = git::run(
        cmd(root)?.args(["cat-file", "--batch"]),
        &request,
        limit,
        false,
        deadline,
    )
    .map_err(|_| "pinned blob batch unavailable")?;
    let mut rest = response.as_slice();
    let mut blobs = Vec::with_capacity(entries.len());
    for entry in entries {
        let size = entry.size.ok_or("missing pinned blob size")?;
        let header = format!("{} blob {size}\n", entry.oid);
        rest = rest
            .strip_prefix(header.as_bytes())
            .ok_or("unexpected pinned blob metadata")?;
        if rest.get(size) != Some(&b'\n') {
            return Err("incomplete pinned blob".into());
        }
        blobs.push(rest[..size].to_vec());
        rest = &rest[size + 1..];
    }
    if !rest.is_empty() {
        return Err("unexpected pinned blob output".into());
    }
    Ok(blobs)
}

pub(super) fn is_file(root: &Path, pin: &str, rel: &str) -> Result<bool> {
    if rel.is_empty() {
        return Ok(false);
    }
    if !full_oid(pin) {
        return Err("invalid review pin".into());
    }
    let rows = parse_tree(&query(
        root,
        &["ls-tree", "-l", "-z", pin, "--", rel],
        8192,
    )?)?;
    Ok(matches!(rows.as_slice(), [e] if e.name == rel && e.kind == "file"))
}
