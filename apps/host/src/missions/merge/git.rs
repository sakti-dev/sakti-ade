//! No shell, real-index resets, staging of user files, user hooks, transports or configured drivers.
//! Candidate construction is indexless (merge-tree + commit-tree); no temporary checkout needed.
use std::{path::Path, process::Stdio, time::Duration};

use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
};

use crate::{
    builds::{git as g, prepare},
    lifecycle_contract::ReviewedProject,
};
use sakti_protocol::{BuildWorktree, WorktreePreparationStatus};

use super::{Acceptance, Conflict, Job, Member, Service, Stop, stopping, store::Intent};

pub(super) type Check<T> = Result<T, &'static str>;
const UNSAFE: &str = "checkout_unavailable";
const FAILED: &str = "git_failed";
pub(super) const MOVED: &str = "review_pin_changed";

async fn bytes(root: &Path, args: &[&str], stop: &Stop) -> Check<Vec<u8>> {
    g::run(root, args, stop).await.map_err(|_| FAILED)
}

async fn text(root: &Path, args: &[&str], stop: &Stop) -> Check<String> {
    g::text(root, args, stop).await.map_err(|_| FAILED)
}

async fn safe(root: &Path, stop: &Stop) -> Check<()> {
    g::no_filters(root, stop).await.map_err(|_| UNSAFE)?;
    // Verify reuses this same driver rejection before its own combination:
    // its existing no_filters probe alone does not catch a configured
    // `merge.*` driver that a tree combination could execute.
    g::no_merge_drivers(root, stop).await.map_err(|_| UNSAFE)?;
    let admin = text(root, &["rev-parse", "--absolute-git-dir"], stop).await?;
    let admin = g::exact(Path::new(&admin)).map_err(|_| UNSAFE)?;
    for name in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
        "BISECT_START",
        "index.lock",
    ] {
        if admin.join(name).try_exists().map_err(|_| UNSAFE)? {
            return Err(UNSAFE);
        }
    }
    if !std::fs::symlink_metadata(admin.join("index")).is_ok_and(|m| m.is_file()) {
        return Err(UNSAFE);
    }
    let files = bytes(root, &["ls-files", "-v", "-z"], stop).await?;
    if files
        .split(|b| *b == 0)
        .any(|f| !f.is_empty() && !f.starts_with(b"H "))
    {
        return Err(UNSAFE);
    }
    Ok(())
}

async fn identity(m: &Member, stop: &Stop) -> Check<()> {
    let actual = g::location(m.location.root.clone(), stop)
        .await
        .map_err(|_| UNSAFE)?;
    if actual != m.location {
        return Err("identity_changed");
    }
    safe(&actual.root, stop).await
}

async fn ancestor(root: &Path, base: &str, descendant: &str, stop: &Stop) -> Check<()> {
    bytes(
        root,
        &["merge-base", "--is-ancestor", base, descendant],
        stop,
    )
    .await?;
    Ok(())
}

async fn pin(root: &Path, branch: &str, expected: &str, stop: &Stop) -> Check<()> {
    if g::tip(root, branch, stop).await.map_err(|_| MOVED)? != expected {
        return Err(MOVED);
    }
    let direct = text(
        root,
        &["for-each-ref", "--format=%(refname):%(symref)", branch],
        stop,
    )
    .await?;
    if direct != format!("{branch}:") {
        return Err(UNSAFE);
    }
    Ok(())
}

/// Only the original registered checkout is eligible. A linked/second/locked/prunable
/// checkout of this branch cannot be inferred safe, even if the root itself is clean.
async fn checked_out(root: &Path, branch: &str, stop: &Stop) -> Check<bool> {
    let list = bytes(root, &["worktree", "list", "--porcelain", "-z"], stop).await?;
    let wanted = format!("branch {branch}");
    let heading = format!("worktree {}", root.to_str().ok_or(UNSAFE)?);
    let mut fields = list.split(|b| *b == 0);
    let mut found = false;
    let mut registered = false;
    while let Some(first) = fields.next() {
        if first.is_empty() {
            continue;
        }
        let here = first == heading.as_bytes();
        registered |= here;
        let mut matches = false;
        let mut blocked = false;
        for field in fields.by_ref().take_while(|v| !v.is_empty()) {
            matches |= field == wanted.as_bytes();
            blocked |= field.starts_with(b"locked") || field.starts_with(b"prunable");
        }
        if matches {
            if !here || found || blocked {
                return Err("foreign_checkout");
            }
            found = true;
        }
    }
    if !registered {
        return Err(UNSAFE);
    }
    if found && text(root, &["symbolic-ref", "--no-recurse", "HEAD"], stop).await? != branch {
        return Err(UNSAFE);
    }
    Ok(found)
}

async fn contents(root: &Path, oid: &str, stop: &Stop) -> Check<()> {
    // Index against exact tree, worktree against index, all other files including ignored.
    bytes(
        root,
        &[
            "diff-index",
            "--cached",
            "--quiet",
            "--ignore-submodules=none",
            oid,
            "--",
        ],
        stop,
    )
    .await
    .map_err(|_| "dirty_target")?;
    // Status refreshes stat information in memory under GIT_OPTIONAL_LOCKS=0.
    // A stat-only change must not block an otherwise identical tracked file.
    let status = bytes(
        root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=no",
            "--no-renames",
            "--ignore-submodules=none",
        ],
        stop,
    )
    .await
    .map_err(|_| "dirty_target")?;
    if status
        .split(|byte| *byte == 0)
        .any(|entry| !entry.is_empty() && entry.get(1) != Some(&b' '))
    {
        return Err("dirty_target");
    }
    if !bytes(root, &["ls-files", "--others", "-z"], stop)
        .await?
        .is_empty()
    {
        return Err("dirty_target");
    }
    Ok(())
}

pub(super) async fn inspect(
    m: &Member,
    p: &ReviewedProject,
    receipt: Option<&String>,
    stop: &Stop,
) -> Check<bool> {
    let root = &m.location.root;
    identity(m, stop).await?;
    let tip = match (&p.merged_commit, receipt) {
        (None, Some(done)) => done,
        _ => &p.target_commit,
    };
    pin(root, &p.target_branch, tip, stop).await?;
    pin(
        root,
        &format!("refs/heads/{}", m.branch),
        &p.mission_commit,
        stop,
    )
    .await?;
    if let Some(merged) = receipt {
        ancestor(root, merged, tip, stop).await.map_err(|_| MOVED)?;
        ancestor(root, &p.mission_commit, merged, stop)
            .await
            .map_err(|_| MOVED)?;
    }
    ancestor(root, &m.base, &p.mission_commit, stop)
        .await
        .map_err(|_| MOVED)?;
    let tree = BuildWorktree {
        project_id: m.project.clone(),
        base_branch: p.target_branch.clone(),
        base_commit: p.mission_commit.clone(),
        branch: m.branch.clone(),
        path: m.tree.to_str().map(str::to_owned),
        status: WorktreePreparationStatus::Ready,
        error_code: None,
    };
    safe(&m.tree, stop).await?;
    prepare::verify(&m.location, &m.tree, &tree, &m.directory, stop)
        .await
        .map_err(|_| "mission_checkout_changed")?;
    let checked = checked_out(root, &p.target_branch, stop).await?;
    if checked {
        contents(root, tip, stop).await?;
    }
    Ok(checked)
}

// Only merge-tree needs exit code 1 and only update-ref needs an interactive stdin.
// Use the same isolated environment and group discipline as builds::git for these.
fn spawn(root: &Path, args: &[&str]) -> Check<Child> {
    let mut cmd = Command::new("git");
    cmd.current_dir(root)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "gc.auto=0",
            "-c",
            "maintenance.auto=false",
            "-c",
            "submodule.recurse=false",
            "-c",
            "core.attributesFile=/dev/null",
            "-c",
            "core.excludesFile=/dev/null",
            "-c",
            "user.name=Sakti",
            "-c",
            "user.email=mission@localhost",
        ])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .process_group(0);
    cmd.spawn().map_err(|_| FAILED)
}

async fn reap(child: &mut Child) {
    if let Some(pid) = child.id().and_then(|p| i32::try_from(p).ok()) {
        // SAFETY: this is the isolated child group, while its leader is still ours.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let _ = child.wait().await;
}

async fn merge_tree(root: &Path, pair: &(String, String), stop: &Stop) -> Check<Conflict> {
    let mut child = spawn(
        root,
        &[
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            "-z",
            &pair.0,
            &pair.1,
        ],
    )?;
    drop(child.stdin.take());
    let mut buf = Vec::new();
    let result = tokio::select! {
        biased;
        () = g::stopped(stop.clone()) => Err(FAILED),
        _ = tokio::time::sleep(Duration::from_secs(25)) => Err(FAILED),
        result = async {
            child.stdout.take().ok_or(FAILED)?.take(131073).read_to_end(&mut buf).await.map_err(|_| FAILED)?;
            if buf.len() > 131072 { return Err(FAILED); }
            child.wait().await.map_err(|_| FAILED)?.code().ok_or(FAILED)
        } => result,
    };
    reap(&mut child).await;
    let code = result?;
    if buf.pop() != Some(0) {
        return Err(FAILED);
    }
    let raw = String::from_utf8(buf).map_err(|_| FAILED)?;
    let mut parts = raw.split('\0');
    let tree = parts.next().filter(|s| g::oid(s)).ok_or(FAILED)?.to_owned();
    let paths: Vec<String> = parts.map(str::to_owned).collect();
    match code {
        1 if !paths.is_empty() && paths.iter().all(|p| !p.is_empty()) => Ok(Conflict {
            conflict_tree: tree,
            paths,
        }),
        _ => Err(FAILED),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Candidate {
    Ready(String),
    Conflict(Conflict),
}

/// The exact commit Merge would deliver for this Project's pinned parents,
/// computed with the shared deterministic machinery in builds::git.
pub(super) async fn combined(m: &Member, p: &ReviewedProject, stop: &Stop) -> Check<Candidate> {
    to_candidate(
        g::combined_commit(&m.location.root, &p.target_commit, &p.mission_commit, stop)
            .await
            .map_err(|_| FAILED)?,
    )
}

fn to_candidate(result: g::Combined) -> Check<Candidate> {
    Ok(match result {
        g::Combined::Ready(oid) => Candidate::Ready(oid),
        g::Combined::Conflict { tree, paths } => Candidate::Conflict(Conflict {
            conflict_tree: tree,
            paths,
        }),
    })
}

/// The authority gate for Merge. The candidate to deliver is the one Verify
/// reviewed, persisted in its pins. Recompute it from the same pinned parents
/// and require exact equality: a moved pin, a diverged target or a stale
/// proof produces candidate_unreviewed and a fresh Verify instead. An
/// unreviewed combined candidate (old-format review of a diverged target)
/// is refused the same way. A recomputed conflict is still reported so the
/// established conflict evidence and repair recovery keep working.
pub(super) async fn candidate(m: &Member, p: &ReviewedProject, stop: &Stop) -> Check<Candidate> {
    let computed = combined(m, p, stop).await?;
    let reviewed = p.merge_candidate.as_deref().unwrap_or(&p.mission_commit);
    match &computed {
        Candidate::Conflict(_) => Ok(computed),
        Candidate::Ready(oid) if oid == reviewed => Ok(computed),
        Candidate::Ready(_) => Err("candidate_unreviewed"),
    }
}

fn json_tokens(blob: Vec<u8>) -> Check<Vec<u8>> {
    // Parse only for validity. Compare lexical bytes, preserving duplicate keys,
    // escapes, key order and numeric precision rather than normalizing via Value.
    serde_json::from_slice::<serde_json::Value>(&blob).map_err(|_| FAILED)?;
    let mut inside = false;
    let mut escape = false;
    let mut tokens = Vec::new();
    for b in blob {
        if !inside && matches!(b, b' ' | b'\r' | b'\n' | b'\t') {
            continue;
        }
        tokens.push(b);
        if escape {
            escape = false;
        } else if inside && b == b'\\' {
            escape = true;
        } else if b == b'"' {
            inside = !inside;
        }
    }
    Ok(tokens)
}

async fn json_file(root: &Path, oid: &str, path: &str, stop: &Stop) -> Check<Vec<u8>> {
    let record = bytes(
        root,
        &["--literal-pathspecs", "ls-tree", "-z", oid, "--", path],
        stop,
    )
    .await?;
    if !record.starts_with(b"100644 blob ") {
        return Err(FAILED);
    }
    json_tokens(bytes(root, &["cat-file", "blob", &format!("{oid}:{path}")], stop).await?)
}

/// An intentionally narrow deterministic proof. The result tree must be the exact reviewed
/// tree, both parents must be pinned, and *all* target differences must be JSON conflicts
/// that differ solely in insignificant JSON whitespace. Other formats require Verify.
pub(super) async fn equivalent(
    job: &Job,
    index: usize,
    proof: &Acceptance,
    stop: &Stop,
) -> Check<()> {
    let req = &proof.request;
    let p = &job.scope.input.projects[index];
    let root = &job.scope.members[index].location.root;
    let candidate = &proof.candidate;
    if req.input != job.scope.input
        || req.leader != job.scope.leader
        || req.project_id != p.project_id
        || !g::oid(candidate)
        || req.evidence_id(candidate).map_err(|_| FAILED)? != proof.evidence_id
    {
        return Err(FAILED);
    }
    // The repair proof re-runs merge-tree; the same configured-driver
    // rejection that guarded the original combination applies here too.
    g::no_merge_drivers(root, stop).await.map_err(|_| FAILED)?;
    let e = merge_tree(
        root,
        &(p.target_commit.clone(), p.mission_commit.clone()),
        stop,
    )
    .await?;
    if e != req.evidence || e.paths.len() > 32 {
        return Err(FAILED);
    }
    let parents = text(root, &["rev-list", "--parents", "-1", candidate], stop).await?;
    if parents != format!("{candidate} {} {}", p.target_commit, p.mission_commit) {
        return Err(FAILED);
    }
    let tree = |oid: &str| format!("{oid}^{{tree}}");
    if text(root, &["rev-parse", &tree(candidate)], stop).await?
        != text(root, &["rev-parse", &tree(&p.mission_commit)], stop).await?
    {
        return Err(FAILED);
    }
    let changed = bytes(
        root,
        &[
            "diff-tree",
            "--no-commit-id",
            "--name-only",
            "-r",
            "-z",
            "--no-renames",
            &p.target_commit,
            candidate,
            "--",
        ],
        stop,
    )
    .await?;
    if changed != (e.paths.join("\0") + "\0").as_bytes() {
        return Err(FAILED);
    }
    for path in &e.paths {
        if !path.ends_with(".json")
            || path.len() > 4096
            || json_file(root, &p.target_commit, path, stop).await?
                != json_file(root, candidate, path, stop).await?
        {
            return Err(FAILED);
        }
    }
    Ok(())
}

fn witness(job: &Job, effect: &Intent) -> String {
    format!(
        "refs/sakti/mission-merge/{}/{}",
        job.id, job.scope.members[effect.index].project
    )
}

async fn line(reader: &mut BufReader<tokio::process::ChildStdout>, expected: &str) -> Check<()> {
    let mut reply = String::new();
    reader.read_line(&mut reply).await.map_err(|_| FAILED)?;
    if reply != expected {
        return Err(FAILED);
    }
    Ok(())
}

/// Prepare locks the expected-old target and a unique witness before touching the index.
/// Git's two-tree operation refuses overwrites; never unconditionally restore on failure.
/// There is no filesystem/ref/SQLite atomic commit. Any mismatched intermediate state
/// remains visible, unacknowledged and blocked for manual inspection.
pub(super) async fn apply(s: &Service, job: &Job, effect: &Intent, stop: &Stop) -> Check<()> {
    let m = &job.scope.members[effect.index];
    let p = &job.scope.input.projects[effect.index];
    let root = &m.location.root;
    let old = &p.target_commit;
    let new = &effect.candidate;
    let marker = witness(job, effect);
    let mut prepared = false;
    let mut child = spawn(
        root,
        &["update-ref", "--no-deref", "--stdin", "-m", &job.id],
    )?;
    let result = tokio::time::timeout(Duration::from_secs(90), async {
        let mut input = child.stdin.take().ok_or(FAILED)?;
        let mut output = BufReader::new(child.stdout.take().ok_or(FAILED)?);
        let batch = format!(
            "start\nupdate {} {new} {old}\ncreate {marker} {new}\nprepare\n",
            p.target_branch
        );
        input
            .write_all(batch.as_bytes())
            .await
            .map_err(|_| FAILED)?;
        line(&mut output, "start: ok\n").await?;
        line(&mut output, "prepare: ok\n").await?;
        prepared = true;
        if inspect(m, p, None, stop).await? != effect.checked_out || stopping(stop) {
            return Err(UNSAFE);
        }
        s.checked(job, |_, _| Box::pin(async { Ok(()) }))
            .await
            .map_err(|e| e.0)?;
        if effect.checked_out && new != old {
            super::checkpoint(&s.root, "prepared").await;
            // No reset semantics. Two-tree unpack refuses a concurrent index/worktree edit.
            bytes(root, &["read-tree", "-m", "-u", old, new], stop).await?;
        }
        identity(m, stop).await?;
        pin(root, &p.target_branch, old, stop).await?;
        if checked_out(root, &p.target_branch, stop).await? != effect.checked_out {
            return Err(UNSAFE);
        }
        if effect.checked_out {
            contents(root, new, stop).await?;
        }
        s.checked(job, |_, _| Box::pin(async { Ok(()) }))
            .await
            .map_err(|e| e.0)?;
        if stopping(stop) {
            return Err(FAILED);
        }
        input.write_all(b"commit\n").await.map_err(|_| FAILED)?;
        drop(input);
        line(&mut output, "commit: ok\n").await?;
        if !child.wait().await.map_err(|_| FAILED)?.success() {
            return Err(FAILED);
        }
        Ok(())
    })
    .await;
    reap(&mut child).await;
    if !prepared
        && !stopping(stop)
        && identity(m, stop).await.is_ok()
        && matches!(pin(root, &p.target_branch, old, stop).await, Err(MOVED))
    {
        // prepare never acknowledged: no checkout or commit command was sent.
        return Err(MOVED);
    }
    result.map_err(|_| FAILED)?
}

pub(super) enum Observed {
    Applied,
    Untouched,
}

pub(super) async fn observe(job: &Job, effect: &Intent, stop: &Stop) -> Check<Observed> {
    let m = &job.scope.members[effect.index];
    let p = &job.scope.input.projects[effect.index];
    let marker = witness(job, effect);
    let root = &m.location.root;
    identity(m, stop).await?;
    if !g::oid(&effect.candidate) {
        return Err(UNSAFE);
    }
    if g::missing_ref(root, &marker, stop)
        .await
        .map_err(|_| FAILED)?
    {
        for path in [&p.target_branch, &marker] {
            if m.location
                .common
                .join(format!("{path}.lock"))
                .try_exists()
                .map_err(|_| UNSAFE)?
            {
                return Err(UNSAFE);
            }
        }
        if inspect(m, p, None, stop).await? != effect.checked_out {
            return Err(UNSAFE);
        }
        return Ok(Observed::Untouched);
    }
    if text(
        root,
        &["for-each-ref", "--format=%(objectname):%(symref)", &marker],
        stop,
    )
    .await?
        != format!("{}:", effect.candidate)
    {
        return Err(UNSAFE);
    }
    if inspect(m, p, Some(&effect.candidate), stop).await? != effect.checked_out {
        return Err(UNSAFE);
    }
    ancestor(root, &p.target_commit, &effect.candidate, stop).await?;
    Ok(Observed::Applied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builds::git as bg;
    use std::fs;
    use tokio::sync::watch;

    #[test]
    fn lexical_proof_preserves_numbers_strings_and_duplicate_keys() {
        let tokens = |s: &str| json_tokens(s.as_bytes().to_vec()).unwrap();
        assert_eq!(tokens(r#"{"a": 1}"#), tokens(r#"{ "a":1 }"#));
        assert_ne!(tokens(r#"{"a": 1,"a":2}"#), tokens(r#"{"a":2}"#));
        assert_ne!(tokens(r#"["a b"]"#), tokens(r#"["ab"]"#));
        assert_ne!(tokens("[9007199254740992]"), tokens("[9007199254740993]"));
        assert!(json_tokens(b"[1 2]".to_vec()).is_err());
    }

    struct Repo {
        _dir: tempfile::TempDir,
        root: std::path::PathBuf,
        stop: watch::Receiver<bool>,
        _keep: watch::Sender<bool>,
    }

    impl Repo {
        async fn run(&self, args: &[&str]) -> String {
            String::from_utf8(bg::run(&self.root, args, &self.stop).await.unwrap())
                .unwrap()
                .trim()
                .to_owned()
        }

        async fn commit(&self, name: &str, body: &str, message: &str) -> String {
            fs::write(self.root.join(name), body).unwrap();
            self.run(&["add", name]).await;
            self.run(&[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@localhost",
                "commit",
                "-qm",
                message,
            ])
            .await;
            self.run(&["rev-parse", "HEAD"]).await
        }

        async fn checkout(&self, args: &[&str]) {
            let mut all = vec!["checkout", "-q"];
            all.extend_from_slice(args);
            self.run(&all).await;
        }

        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("r");
            fs::create_dir(&root).unwrap();
            let (_keep, stop) = watch::channel(false);
            Self {
                _dir: dir,
                root,
                stop,
                _keep,
            }
        }

        async fn init(&self) {
            self.run(&["init", "-q", "-b", "main"]).await;
        }
    }

    fn pin(mission: &str, target: &str, candidate: Option<&str>) -> ReviewedProject {
        ReviewedProject {
            project_id: "p".into(),
            mission_commit: mission.to_owned(),
            target_branch: "refs/heads/main".into(),
            target_commit: target.to_owned(),
            merged_commit: None,
            merge_candidate: candidate.map(str::to_owned),
        }
    }

    fn member(repo: &Repo) -> Member {
        Member {
            project: "p".into(),
            location: serde_json::from_str(
                &serde_json::json!({
                    "root": repo.root,
                    "common": repo.root.join(".git"),
                    "root_id": "1:1",
                    "common_id": "1:2"
                })
                .to_string(),
            )
            .unwrap(),
            base: "a".repeat(40),
            branch: "sakti/m/x/p".into(),
            tree: repo.root.clone(),
            directory: "1:3".into(),
        }
    }

    #[tokio::test]
    async fn merge_authority_requires_the_reviewed_candidate_or_a_fast_forward() {
        let repo = Repo::new();
        repo.init().await;
        let base = repo.commit("data.json", "{\"a\":0}\n", "base").await;
        repo.checkout(&["-b", "mission", &base]).await;
        let mission = repo.commit("data.json", "{\"a\": 1}\n", "mission").await;
        repo.checkout(&["main"]).await;
        fs::write(repo.root.join("independent"), "target\n").unwrap();
        repo.run(&["add", "independent"]).await;
        repo.run(&[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@localhost",
            "commit",
            "-qm",
            "target",
        ])
        .await;
        let target = repo.run(&["rev-parse", "HEAD"]).await;
        let m = member(&repo);
        let (_keep, stop) = watch::channel(false);

        // Diverged pair: an old-format review without a candidate pin is
        // refused even though a clean combination exists.
        let computed = combined(&m, &pin(&mission, &target, None), &stop)
            .await
            .unwrap();
        let Candidate::Ready(oid) = &computed else {
            panic!("expected a clean combination");
        };
        assert_ne!(oid, &mission);
        assert_eq!(
            candidate(&m, &pin(&mission, &target, None), &stop).await,
            Err("candidate_unreviewed")
        );
        // A different candidate pin is refused; the exact reviewed one passes.
        assert_eq!(
            candidate(&m, &pin(&mission, &target, Some(&base)), &stop).await,
            Err("candidate_unreviewed")
        );
        assert_eq!(
            candidate(&m, &pin(&mission, &target, Some(oid)), &stop).await,
            Ok(Candidate::Ready(oid.clone()))
        );
        // Fast-forward to the Mission commit reviews and merges without a pin.
        assert_eq!(
            candidate(&m, &pin(&mission, &base, None), &stop).await,
            Ok(Candidate::Ready(mission.clone()))
        );
        // Fast-forward where the target already contains the Mission work:
        // the delivered content is the target tip, and an unreviewed
        // divergence from the pins is still refused.
        assert_eq!(
            candidate(&m, &pin(&base, &target, None), &stop).await,
            Err("candidate_unreviewed")
        );
        assert_eq!(
            candidate(&m, &pin(&base, &target, Some(&target)), &stop).await,
            Ok(Candidate::Ready(target.clone()))
        );
    }
}
