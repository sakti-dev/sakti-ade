//! Blocking, read-only Git plumbing. A model never supplies a revision, Git argument, or OS path.

use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    str,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const MAX_CANDIDATES: usize = 256;
const MAX_LIST_BYTES: usize = 12 * 1024;
const MAX_BLOB: usize = 32 * 1024;
// Internal scan ceilings also apply before the first eligible path is found.
const MAX_TREE_BYTES: usize = 4 * 1024 * 1024;
const MAX_INSPECTED: usize = 512;
const BATCH: usize = 32;
const GIT_TIME: Duration = Duration::from_secs(8);

#[derive(Clone, Debug)]
pub(crate) struct GitCheckout {
    pub(crate) root: PathBuf,
    pub(crate) common_dir: PathBuf,
    pub(crate) commit: String,
}

#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    pub(crate) path: String,
    pub(crate) oid: String,
    pub(crate) size: usize,
    commit: String,
}

#[derive(Debug)]
pub(crate) struct GitError;

// Resolve the executable using the Host's absolute search directories, not the repository's cwd.
// Start with no inherited Git/environment overrides. These builtins do not invoke filters,
// hooks, diff drivers or repository commands. Fail closed on Git without --no-lazy-fetch.
pub(crate) fn command() -> Result<Command, GitError> {
    let path = env::var_os("PATH").ok_or(GitError)?;
    let git = env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("git"))
        .find(|file| file.is_file())
        .ok_or(GitError)?;
    let mut cmd = Command::new(git);
    cmd.env_clear()
        .env("LC_ALL", "C")
        .env("PATH", "/dev/null")
        .env("GIT_EXEC_PATH", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .args([
            "--no-pager",
            "--no-lazy-fetch",
            "--no-replace-objects",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "protocol.allow=never",
            "-c",
            "maintenance.auto=false",
        ]);
    Ok(cmd)
}

// On early return terminate and reap before joining the pipe readers/writers.
struct Reap(Child);

impl Drop for Reap {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

fn wait(child: &mut Child, deadline: Instant) -> Result<ExitStatus, GitError> {
    loop {
        if let Some(status) = child.try_wait().map_err(|_| GitError)? {
            return Ok(status);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(GitError);
        }
        thread::sleep(left.min(Duration::from_millis(2)));
    }
}

// The one allowed partial response is an inventory prefix, cut at a NUL record boundary.
// Object data and registration metadata must always be complete and from a successful command.
pub(crate) fn run(
    cmd: &mut Command,
    input: &[u8],
    limit: usize,
    allow_tree_prefix: bool,
    deadline: Instant,
) -> Result<Vec<u8>, GitError> {
    if Instant::now() >= deadline {
        return Err(GitError);
    }
    thread::scope(|scope| {
        let mut child = Reap(
            cmd.stdin(if input.is_empty() {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| GitError)?,
        );
        let stdout = child.0.stdout.take().ok_or(GitError)?;
        let (tx, rx) = mpsc::channel();
        let _reader = scope.spawn(move || {
            let mut bytes = Vec::new();
            let result = stdout.take((limit + 1) as u64).read_to_end(&mut bytes);
            let _ = tx.send(result.map(|_| bytes));
        });
        let writer = child
            .0
            .stdin
            .take()
            .map(|mut stdin| scope.spawn(move || stdin.write_all(input)));
        let mut bytes = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| GitError)?
            .map_err(|_| GitError)?;
        if bytes.len() > limit {
            if !allow_tree_prefix {
                return Err(GitError);
            }
            bytes.truncate(limit);
            let complete = bytes.iter().rposition(|&b| b == 0).map_or(0, |i| i + 1);
            bytes.truncate(complete);
            return Ok(bytes);
        }
        if !wait(&mut child.0, deadline)?.success() {
            return Err(GitError);
        }
        if let Some(writer) = writer {
            writer.join().map_err(|_| GitError)?.map_err(|_| GitError)?;
        }
        Ok(bytes)
    })
}

fn query(path: &Path, args: &[&str], deadline: Instant) -> Result<Vec<u8>, GitError> {
    run(
        command()?.arg("-C").arg(path).arg("rev-parse").args(args),
        &[],
        16 * 1024,
        false,
        deadline,
    )
}

fn absolute_path_line(bytes: &[u8]) -> Result<PathBuf, GitError> {
    let text = str::from_utf8(bytes.strip_suffix(b"\n").ok_or(GitError)?).map_err(|_| GitError)?;
    let path = Path::new(text);
    if !path.is_absolute() {
        return Err(GitError);
    }
    fs::canonicalize(path).map_err(|_| GitError)
}

fn full_oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Suggest a local base from origin's declared default or a sole local branch.
pub(crate) fn default_branch(path: &Path) -> Result<Option<String>, GitError> {
    let deadline = Instant::now() + GIT_TIME;
    let remote = run(
        command()?.arg("-C").arg(path).args([
            "symbolic-ref",
            "--quiet",
            "refs/remotes/origin/HEAD",
        ]),
        &[],
        4096,
        false,
        deadline,
    );
    if let Ok(bytes) = remote {
        let remote = str::from_utf8(&bytes)
            .map_err(|_| GitError)?
            .trim_end_matches('\n');
        if let Some(branch) = remote.strip_prefix("refs/remotes/origin/") {
            let local = format!("refs/heads/{branch}");
            if query(
                path,
                &[
                    "--verify",
                    "--end-of-options",
                    &format!("{local}^{{commit}}"),
                ],
                deadline,
            )
            .is_ok()
            {
                return Ok(Some(local));
            }
        }
        return Ok(None);
    }
    let bytes = run(
        command()?.arg("-C").arg(path).args([
            "for-each-ref",
            "--count=2",
            // Mission and Worker refs share the checkout's object store.
            "--exclude=refs/heads/sakti/",
            "--format=%(refname)",
            "refs/heads/",
        ]),
        &[],
        4096,
        false,
        deadline,
    )?;
    let text = str::from_utf8(&bytes).map_err(|_| GitError)?;
    let mut branches = text.lines();
    let first = branches.next();
    Ok(if branches.next().is_none() {
        first.map(str::to_owned)
    } else {
        None
    })
}

/// List up to 200 local branch refs (`refs/heads/...`), excluding internal Sakti refs.
pub(crate) fn local_branches(path: &Path) -> Result<Vec<String>, GitError> {
    let deadline = Instant::now() + GIT_TIME;
    let bytes = run(
        command()?.arg("-C").arg(path).args([
            "for-each-ref",
            "--count=200",
            "--exclude=refs/heads/sakti/",
            "--format=%(refname)",
            "refs/heads/",
        ]),
        &[],
        64 * 1024,
        false,
        deadline,
    )?;
    let text = str::from_utf8(&bytes).map_err(|_| GitError)?;
    Ok(text
        .lines()
        .filter(|line| line.starts_with("refs/heads/"))
        .map(str::to_owned)
        .collect())
}

pub(crate) fn checkout(path: &Path) -> Result<GitCheckout, GitError> {
    if !path.is_absolute() {
        return Err(GitError);
    }
    let dir = fs::canonicalize(path).map_err(|_| GitError)?;
    if !dir.is_dir() {
        return Err(GitError);
    }
    let deadline = Instant::now() + GIT_TIME;
    if query(
        &dir,
        &["--is-inside-work-tree", "--is-bare-repository"],
        deadline,
    )? != b"true\nfalse\n"
    {
        return Err(GitError);
    }
    let root = absolute_path_line(&query(
        &dir,
        &["--path-format=absolute", "--show-toplevel"],
        deadline,
    )?)?;
    if !dir.starts_with(&root) {
        return Err(GitError);
    }
    let common_dir = absolute_path_line(&query(
        &root,
        &["--path-format=absolute", "--git-common-dir"],
        deadline,
    )?)?;
    let head = query(
        &root,
        &["--verify", "--end-of-options", "HEAD^{commit}"],
        deadline,
    )?;
    let commit = str::from_utf8(head.strip_suffix(b"\n").ok_or(GitError)?).map_err(|_| GitError)?;
    if !full_oid(commit) {
        return Err(GitError);
    }
    Ok(GitCheckout {
        root,
        common_dir,
        commit: commit.to_owned(),
    })
}

fn eligible(path: &str) -> bool {
    if path.is_empty() || path.contains('\\') || path.chars().any(char::is_control) {
        return false;
    }
    let lowered = path.to_ascii_lowercase();
    if lowered.split('/').any(|p| {
        p.is_empty()
            || p.starts_with('.')
            || matches!(
                p,
                "node_modules" | "vendor" | "target" | "dist" | "__pycache__" | "coverage"
            )
    }) {
        return false;
    }
    let name = lowered.rsplit('/').next().unwrap_or_default();
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    let local_config = matches!(
        ext,
        "ini" | "cfg" | "conf" | "json" | "jsonc" | "toml" | "yaml" | "yml" | "properties"
    ) && (name.starts_with("config.")
        || name.starts_with("settings.")
        || name.starts_with("appsettings.")
        || name.contains(".local."));
    if local_config
        || name == "config"
        || name.ends_with(".min.js")
        || name.ends_with(".min.css")
        || name.starts_with("id_")
        || name.contains("credentials")
        || name.contains("secret")
        || name.ends_with(".lock")
        || matches!(
            name,
            "package-lock.json" | "pnpm-lock.yaml" | "npm-shrinkwrap.json"
        )
    {
        return false;
    }
    !matches!(
        ext,
        "env"
            | "tfstate"
            | "log"
            | "ndjson"
            | "dump"
            | "bak"
            | "pem"
            | "der"
            | "key"
            | "p8"
            | "p12"
            | "pfx"
            | "kdbx"
            | "jks"
            | "crt"
            | "cer"
            | "map"
            | "bin"
            | "dat"
            | "sqlite"
            | "sqlite3"
            | "db"
            | "pdf"
            | "zip"
            | "tar"
            | "gz"
            | "tgz"
            | "bz2"
            | "xz"
            | "zst"
            | "7z"
            | "rar"
            | "wasm"
            | "exe"
            | "dll"
            | "so"
            | "dylib"
            | "class"
            | "o"
            | "a"
            | "jar"
            | "apk"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "ico"
            | "mp3"
            | "mp4"
            | "woff"
            | "woff2"
            | "ttf"
            | "otf"
    )
}

fn entry(record: &[u8], commit: &str) -> Option<Candidate> {
    // --long -z: mode SP type SP object SP padded-size TAB raw path NUL.
    let tab = record.iter().position(|&b| b == b'\t')?;
    let mut meta = str::from_utf8(&record[..tab])
        .ok()?
        .split_ascii_whitespace();
    if !matches!(meta.next()?, "100644" | "100755") || meta.next()? != "blob" {
        return None;
    }
    let oid = meta.next()?;
    let size: usize = meta.next()?.parse().ok()?;
    let path = str::from_utf8(&record[tab + 1..]).ok()?;
    if meta.next().is_some() || !full_oid(oid) || !(1..=MAX_BLOB).contains(&size) || !eligible(path)
    {
        return None;
    }
    Some(Candidate {
        path: path.to_owned(),
        oid: oid.to_owned(),
        size,
        commit: commit.to_owned(),
    })
}

fn source_text(bytes: &[u8]) -> Option<&str> {
    let text = str::from_utf8(bytes).ok()?;
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
    {
        return None;
    }
    // PEM keys can be tracked as generic text files (without a key-like filename).
    if text
        .lines()
        .any(|line| line.contains("-----BEGIN ") && line.contains("PRIVATE KEY-----"))
    {
        return None;
    }
    Some(text)
}

// Use full object IDs from Git's committed tree only, never HEAD:path or revision syntax
// constructed from a model response. --batch without filters/textconv returns raw blobs.
fn blobs(
    repo: &GitCheckout,
    items: &[Candidate],
    deadline: Instant,
) -> Result<Vec<Option<String>>, GitError> {
    let mut input = Vec::new();
    let mut limit = 0;
    for item in items {
        if item.commit != repo.commit || !full_oid(&item.oid) || item.size > MAX_BLOB {
            return Err(GitError);
        }
        input.extend_from_slice(item.oid.as_bytes());
        input.push(b'\n');
        limit += item.size + 100; // full ID, type, decimal size and delimiters
    }
    let output = run(
        command()?
            .arg("--git-dir")
            .arg(&repo.common_dir)
            .args(["cat-file", "--batch"]),
        &input,
        limit,
        false,
        deadline,
    )?;
    let mut rest = output.as_slice();
    let mut results = Vec::with_capacity(items.len());
    for item in items {
        let newline = rest.iter().position(|&b| b == b'\n').ok_or(GitError)?;
        let header = str::from_utf8(&rest[..newline]).map_err(|_| GitError)?;
        let mut fields = header.split(' ');
        if fields.next() != Some(item.oid.as_str())
            || fields.next() != Some("blob")
            || fields.next().and_then(|s| s.parse::<usize>().ok()) != Some(item.size)
            || fields.next().is_some()
        {
            return Err(GitError);
        }
        rest = &rest[newline + 1..];
        if rest.get(item.size) != Some(&b'\n') {
            return Err(GitError);
        }
        results.push(source_text(&rest[..item.size]).map(str::to_owned));
        rest = &rest[item.size + 1..];
    }
    if !rest.is_empty() {
        return Err(GitError);
    }
    Ok(results)
}

pub(crate) fn candidates(repo: &GitCheckout) -> Result<Vec<Candidate>, GitError> {
    if !full_oid(&repo.commit) {
        return Err(GitError);
    }
    let deadline = Instant::now() + GIT_TIME;
    let tree = run(
        command()?.arg("--git-dir").arg(&repo.common_dir).args([
            "ls-tree",
            "-rzl",
            "--full-tree",
            &repo.commit,
        ]),
        &[],
        MAX_TREE_BYTES,
        true,
        deadline,
    )?;
    if !tree.is_empty() && tree.last() != Some(&0) {
        return Err(GitError);
    }
    let scanned: Vec<_> = tree
        .split(|&b| b == 0)
        .filter_map(|record| entry(record, &repo.commit))
        .take(MAX_INSPECTED)
        .collect();
    let mut listing = Vec::new();
    let mut bytes = 2; // JSON array brackets, including quotes/escapes and separators below.
    for batch in scanned.chunks(BATCH) {
        let texts = blobs(repo, batch, deadline)?;
        for (item, text) in batch.iter().zip(texts) {
            if text.as_deref().is_none_or(|text| text.trim().is_empty()) {
                continue;
            }
            let additional = serde_json::to_vec(&item.path).map_err(|_| GitError)?.len()
                + usize::from(!listing.is_empty());
            if bytes + additional > MAX_LIST_BYTES {
                continue;
            }
            listing.push(item.clone());
            bytes += additional;
            if listing.len() == MAX_CANDIDATES {
                return Ok(listing);
            }
        }
    }
    Ok(listing)
}

pub(crate) fn text(repo: &GitCheckout, item: &Candidate) -> Result<Option<String>, GitError> {
    blobs(repo, std::slice::from_ref(item), Instant::now() + GIT_TIME)?
        .pop()
        .ok_or(GitError)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OID: &str = "6dbf7cf14756e148433078d0105e0f93f98288a8";

    #[test]
    fn raw_records_are_mode_size_and_path_checked() {
        let entry_for = |mode: &str, size: usize, path: &str| {
            entry(
                format!("{mode} blob {OID}   {size}\t{path}").as_bytes(),
                OID,
            )
        };
        assert_eq!(entry_for("100755", 10, "a b.rs").unwrap().path, "a b.rs");
        assert!(entry_for("100644", MAX_BLOB, "src/api.md").is_some());
        for (mode, size, path) in [
            ("100644", MAX_BLOB + 1, "big.txt"),
            ("120000", 10, "link.txt"),
            ("160000", 10, "submodule"),
            ("100644", 10, "../etc/file"),
            ("100644", 10, "dir/.env"),
            ("100644", 10, "vendor/demo.rs"),
            ("100644", 10, "dir/DEPLOY.KEY"),
            ("100644", 10, "settings.local.json"),
        ] {
            assert!(entry_for(mode, size, path).is_none());
        }
    }

    #[test]
    fn text_is_validated_from_blob_bytes_not_just_the_filename() {
        assert_eq!(source_text("a\r\nβ\tb".as_bytes()), Some("a\r\nβ\tb"));
        assert_eq!(source_text(b"abc\0def"), None);
        assert_eq!(source_text(&[0xff]), None);
        assert_eq!(source_text(b"-----BEGIN OPENSSH PRIVATE KEY-----"), None);
    }
}
