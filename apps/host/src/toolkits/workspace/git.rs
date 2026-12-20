//! Only plumbing runs in the original repository. Commands that inspect a worktree
//! run with a private Git directory, copied index, and no repository config,
//! so attributes cannot select a configured clean/process/diff driver.
use super::super::codemode::roles::capabilities;
use super::{
    Result, ToolError,
    paths::{PathPolicy, full_oid, relative},
};
use crate::projects::git;
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const OUTPUT: usize = 256 * 1024;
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

fn line(root: &Path, args: &[&str]) -> Result<String> {
    String::from_utf8(query(root, args, 8192)?)
        .map(|s| s.trim_end_matches('\n').into())
        .map_err(|_| "non-UTF-8 Git metadata".into())
}

fn verify_rev(root: &Path, s: &str, pin: Option<&str>) -> Result<String> {
    if s.is_empty() || s.starts_with('-') || s.len() > 1024 || s.chars().any(char::is_control) {
        return Err("invalid revision".into());
    }
    if let Some(pin) = pin {
        return if s == pin {
            Ok(pin.into())
        } else {
            Err("revision is outside pinned review".into())
        };
    }
    let oid = line(
        root,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{s}^{{commit}}"),
        ],
    )?;
    if !full_oid(&oid) {
        return Err("invalid commit".into());
    }
    Ok(oid)
}

fn index_file(path: impl AsRef<Path>) -> io::Result<fs::File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular index"));
    }
    Ok(file)
}

struct Snapshot {
    dir: tempfile::TempDir,
    objects: PathBuf,
    pinned: bool,
}

impl Snapshot {
    fn new(root: &Path, head: Option<&str>, index: bool, pinned: bool) -> Result<Self> {
        let objects = PathBuf::from(line(
            root,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "objects",
            ],
        )?);
        if !objects.is_absolute() {
            return Err("invalid object store".into());
        }
        let dir = tempfile::tempdir()?;
        fs::create_dir(dir.path().join("refs"))?;
        fs::create_dir(dir.path().join("empty-worktree"))?;
        fs::create_dir(dir.path().join("objects"))?;
        fs::write(
            dir.path().join("HEAD"),
            head.map_or_else(|| "ref: refs/heads/unborn\n".into(), |h| format!("{h}\n")),
        )?;
        match line(root, &["rev-parse", "--show-object-format"])?.as_str() {
            "sha1" => (),
            "sha256" => fs::write(
                dir.path().join("config"),
                "[core]\nrepositoryformatversion=1\n[extensions]\nobjectFormat=sha256\n",
            )?,
            _ => return Err("unsupported object format".into()),
        }
        if index {
            let location = line(
                root,
                &["rev-parse", "--path-format=absolute", "--git-path", "index"],
            )?;
            match index_file(location) {
                Ok(file) => {
                    let mut copy = fs::File::create(dir.path().join("index"))?;
                    if io::copy(&mut file.take(INVENTORY as u64 + 1), &mut copy)? > INVENTORY as u64
                    {
                        return Err("index exceeds inspection budget".into());
                    }
                    // Split indexes reference a sharedindex.<oid> adjacent to the real index.
                    let shared = line(
                        root,
                        &["rev-parse", "--path-format=absolute", "--shared-index-path"],
                    )?;
                    if !shared.is_empty() {
                        let source = Path::new(&shared);
                        let n = source
                            .file_name()
                            .and_then(|s| s.to_str())
                            .filter(|s| s.strip_prefix("sharedindex.").is_some_and(full_oid))
                            .ok_or("invalid split index")?;
                        let mut copy = fs::File::create(dir.path().join(n))?;
                        if io::copy(
                            &mut index_file(source)?.take(INVENTORY as u64 + 1),
                            &mut copy,
                        )? > INVENTORY as u64
                        {
                            return Err("split index too large".into());
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(Self {
            dir,
            objects,
            pinned,
        })
    }
    fn command(&self, root: &Path) -> Result<Command> {
        let empty = self.dir.path().join("empty-worktree");
        let cwd = if self.pinned { empty.as_path() } else { root };
        let mut c = cmd(cwd)?;
        c.env("GIT_DIR", self.dir.path())
            .env("GIT_WORK_TREE", cwd)
            .env("GIT_OBJECT_DIRECTORY", &self.objects)
            .env("GIT_ATTR_SOURCE", "HEAD");
        Ok(c)
    }

    fn run(&self, root: &Path, args: &[&str], limit: usize) -> Result<Vec<u8>> {
        bytes(self.command(root)?.args(args), limit)
    }

    fn preview(&self, root: &Path, args: &[String], limit: usize) -> Result<(String, bool)> {
        use std::{
            process::{Child, Stdio},
            sync::mpsc,
            thread,
        };
        struct Reap(Child);
        impl Drop for Reap {
            fn drop(&mut self) {
                if !matches!(self.0.try_wait(), Ok(Some(_))) {
                    let _ = self.0.kill();
                }
                let _ = self.0.wait();
            }
        }
        // The reader only allocates limit+1. Kill/reap even after early prefix return
        // or timeout; no giant patch is first materialized in Host memory.
        thread::scope(|scope| {
            let mut child = Reap(
                self.command(root)?
                    .args(args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()?,
            );
            let deadline = Instant::now() + Duration::from_secs(12);
            let out = child.0.stdout.take().ok_or("missing Git output")?;
            let (tx, rx) = mpsc::channel();
            scope.spawn(move || {
                let mut buf = Vec::new();
                let result = out
                    .take(limit as u64 + 1)
                    .read_to_end(&mut buf)
                    .map(|_| buf);
                let _ = tx.send(result);
            });
            let raw = rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| "Git preview timed out")??;
            if raw.len() > limit {
                return Ok(bounded(&raw, limit));
            }
            loop {
                if let Some(status) = child.0.try_wait()? {
                    return if status.success() {
                        Ok(bounded(&raw, limit))
                    } else {
                        Err("Git preview unavailable".into())
                    };
                }
                if Instant::now() >= deadline {
                    return Err("Git preview timed out".into());
                }
                thread::sleep(Duration::from_millis(2));
            }
        })
    }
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

fn bounded(b: &[u8], limit: usize) -> (String, bool) {
    let n = b.len().min(limit);
    let mut text = String::from_utf8_lossy(&b[..n]).into_owned();
    let cut = n < b.len() || text.len() > limit;
    text.truncate(text.floor_char_boundary(text.len().min(limit)));
    (text, cut)
}

fn split_records(b: &[u8]) -> impl Iterator<Item = &[u8]> {
    b.split(|c| *c == 0).filter(|v| !v.is_empty())
}

pub(crate) fn execute(policy: &PathPolicy, name: &str, a: &Value) -> Result<Value> {
    let p = policy.project(a["project"].as_str())?;
    let root = p.worktree_root.as_path();
    let pin = if capabilities(policy.role).commit_pinned_only {
        Some(
            p.pinned_commit
                .as_deref()
                .filter(|s| full_oid(s))
                .ok_or("missing immutable review pin")?,
        )
    } else {
        None
    };
    let mut paths: Vec<&str> = a["paths"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    paths.extend(a["path"].as_str());
    for path in &paths {
        relative(Path::new(path))?;
    }
    if name == "git_branches" && pin.is_some() {
        return Ok(json!({"current":null,"branches":[]}));
    }
    if name == "git_status"
        && let Some(pin) = pin
    {
        return Ok(
            json!({"branch":null,"head":pin,"dirty":false,"staged":[],"unstaged":[],"untracked":[]}),
        );
    }
    let current = || line(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok();
    if name == "git_branches" {
        let branch = current();
        let raw = query(
            root,
            &[
                "for-each-ref",
                "--format=%(refname:strip=2)%00%(objectname)",
                "refs/heads/",
            ],
            INVENTORY,
        )?;
        let rows = std::str::from_utf8(&raw)
            .map_err(|_| "invalid branch data")?
            .lines()
            .map(|l| {
                let (n, o) = l.split_once('\0').ok_or("invalid branch record")?;
                Ok(json!({"name":n,"oid":o,"is_current":branch.as_deref()==Some(n)}))
            })
            .collect::<Result<Vec<_>>>()?;
        return Ok(json!({"current":branch,"branches":rows}));
    }
    let head = match pin {
        Some(pin) => Some(pin.into()),
        None => verify_rev(root, "HEAD", None).ok(),
    };
    let needs_index =
        name == "git_status" || (name == "git_diff" && pin.is_none() && a["head"].is_null());
    let snap = Snapshot::new(root, head.as_deref(), needs_index, pin.is_some())?;
    let run = |args: &[&str]| snap.run(root, args, INVENTORY);
    let paths_after = |args: &mut Vec<String>| {
        args.push("--".into());
        args.extend(paths.iter().map(|p| p.to_string()));
    };
    let strings = |args: &[String]| run(&args.iter().map(String::as_str).collect::<Vec<_>>());
    match name {
        "git_status" => {
            let raw = run(&[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--no-renames",
                "--ignore-submodules=all",
            ])?;
            let (mut staged, mut unstaged, mut untracked) = (vec![], vec![], vec![]);
            for row in split_records(&raw) {
                if row.len() < 4 {
                    return Err("invalid Git status".into());
                }
                let path = String::from_utf8_lossy(&row[3..]);
                if row.starts_with(b"?? ") {
                    untracked.push(path.into_owned());
                    continue;
                }
                if row[0] != b' ' {
                    staged.push(path.clone().into_owned());
                }
                if row[1] != b' ' {
                    unstaged.push(path.into_owned());
                }
            }
            Ok(
                json!({"branch":current(),"head":head,"dirty":!(staged.is_empty()&&unstaged.is_empty()&&untracked.is_empty()),"staged":staged,"unstaged":unstaged,"untracked":untracked}),
            )
        }
        "git_diff" => {
            let base = a["base"]
                .as_str()
                .map(|s| verify_rev(root, s, pin))
                .transpose()?;
            let end = a["head"]
                .as_str()
                .map(|s| verify_rev(root, s, pin))
                .transpose()?;
            if pin.is_some() {
                // A single supplied immutable tree; never reveal a parent-only deletion.
                return Ok(json!({"diff":"","stat":"","truncated":false}));
            }
            let mut args: Vec<String> = [
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--ignore-submodules=all",
                "--no-renames",
                "--no-color",
            ]
            .map(str::to_owned)
            .into();
            if end.is_some() && base.is_none() {
                args.push(head.ok_or("no HEAD")?);
            }
            args.extend(base);
            args.extend(end);
            let mut stats = args.clone();
            stats.push("--stat".into());
            paths_after(&mut stats);
            paths_after(&mut args);
            let (stat, tr) = snap.preview(root, &stats, OUTPUT)?;
            let (diff, cut) = if a["stat_only"] == true {
                (String::new(), false)
            } else {
                snap.preview(root, &args, OUTPUT.saturating_sub(stat.len()))?
            };
            Ok(json!({"diff":diff,"stat":stat,"truncated":tr||cut}))
        }
        "git_log" | "git_show" => {
            let rev = verify_rev(root, a["rev"].as_str().or(pin).unwrap_or("HEAD"), pin)?;
            if name == "git_log" {
                let n = if pin.is_some() {
                    a["limit"].as_u64().unwrap_or(1).min(1)
                } else {
                    a["limit"].as_u64().unwrap_or(20).min(100)
                };
                if n == 0 {
                    return Ok(json!({"commits":[]}));
                }
                let mut args: Vec<String> = [
                    "log",
                    "--no-notes",
                    "--no-decorate",
                    "--no-show-signature",
                    "-z",
                    "--format=%H%x00%h%x00%an%x00%aI%x00%s",
                ]
                .map(str::to_owned)
                .into();
                if pin.is_some() {
                    args.push("--no-walk".into());
                }
                args.extend([format!("-{n}"), rev]);
                paths_after(&mut args);
                let raw = strings(&args)?;
                let records = raw
                    .strip_suffix(&[0])
                    .unwrap_or(&raw)
                    .split(|b| *b == 0)
                    .collect::<Vec<_>>();
                let mut commits = vec![];
                if !raw.is_empty() {
                    for r in records.chunks(5) {
                        let [o, s, a, d, m] = r else {
                            return Err("invalid log record".into());
                        };
                        if pin.is_some_and(|p| p.as_bytes() != *o) {
                            return Err("log outside review pin".into());
                        }
                        let text = String::from_utf8_lossy;
                        commits.push(json!({"oid":text(o),"short_oid":text(s),"author":text(a),"date":text(d),"subject":text(m)}));
                    }
                }
                return Ok(json!({"commits":commits}));
            }
            let info = run(&[
                "show",
                "-s",
                "--no-notes",
                "--no-show-signature",
                "--format=%s%x00%b",
                &rev,
                "--",
            ])?;
            let i = info
                .iter()
                .position(|b| *b == 0)
                .ok_or("invalid commit message")?;
            let (subject, t1) = bounded(&info[..i], OUTPUT);
            let (body, t2) = bounded(&info[i + 1..], OUTPUT.saturating_sub(subject.len()));
            // For a pin, compare the empty tree to the supplied commit, not its parent.
            let mut args: Vec<String> = if pin.is_some() {
                let null = snap.run(root, &["hash-object", "-t", "tree", "--stdin"], 128)?;
                let empty = String::from_utf8(null).map_err(|_| "invalid empty tree id")?;
                vec!["diff".into(), empty.trim().into(), rev.clone()]
            } else {
                vec!["show".into(), "--format=".into(), rev.clone()]
            };
            args.extend(
                [
                    "--no-notes",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-renames",
                    "--ignore-submodules=all",
                    "--no-color",
                ]
                .map(str::to_owned),
            );
            if pin.is_some() {
                args.retain(|v| v != "--no-notes");
            }
            if a["stat_only"] == true {
                args.push("--stat".into());
            }
            paths_after(&mut args);
            let (diff, t3) = snap.preview(
                root,
                &args,
                OUTPUT.saturating_sub(subject.len() + body.len()),
            )?;
            Ok(
                json!({"oid":rev,"subject":subject,"body":body.trim_end(),"diff":diff,"truncated":t1||t2||t3}),
            )
        }
        _ => Err(ToolError::from("unknown Git binding")),
    }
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
