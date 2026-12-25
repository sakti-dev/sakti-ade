//! Execute one approved baseline script against an isolated snapshot of the candidate.
use std::{
    borrow::Cow,
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use sakti_protocol::{VerificationCheck, VerificationCheckSnapshot};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{self, AsyncRead, AsyncReadExt},
    process::Command,
    sync::watch,
};

use super::{git, review, store::Member, uuid};
use crate::{
    builds::git as repo,
    lifecycle_contract::{ReviewFinding, ReviewedProject},
};

const UNAVAILABLE: &str = "verification_check_unavailable";
const OUTPUT_LIMIT: u64 = 1024;

pub(crate) async fn run_contract_freeze(
    root: &Path,
    mission: &str,
    project: &str,
    approved: crate::builds::freeze::ApprovedCheck,
    stop: &watch::Receiver<bool>,
) -> Result<crate::builds::freeze::CheckReceipt, String> {
    let mut conn =
        crate::db::connect_sqlite(&root.join("host.sqlite3"), crate::db::Policy::Observation)
            .await
            .map_err(|_| UNAVAILABLE)?;
    let (target, branch, location, directory, path): (String, String, String, String, String) =
        reylo::sqlx::query_as(
            "SELECT m.base_branch,m.branch,m.location,m.directory_id,m.path
         FROM build_authorizations b JOIN build_members m USING(build_id)
         WHERE b.mission_id=? AND m.project_id=? AND b.state='ready' AND m.state='ready'",
        )
        .bind(mission)
        .bind(project)
        .fetch_one(&mut conn)
        .await
        .map_err(|_| UNAVAILABLE)?;
    drop(conn);
    let member = Member {
        id: project.to_owned(),
        target: target.clone(),
        base: approved.base_commit.clone(),
        branch,
        location,
        directory,
        path,
        head: approved.commit.clone(),
        merged: None,
        proof: None,
    };
    let pin = ReviewedProject {
        project_id: project.to_owned(),
        mission_commit: approved.commit.clone(),
        target_branch: target,
        target_commit: approved.base_commit,
        merged_commit: None,
        // The freeze proves the prepared unpublished candidate itself; there
        // is no separate combined merge target at this boundary.
        merge_candidate: None,
    };
    let receipt = run(
        root,
        &approved.script,
        approved.snapshot.as_ref(),
        &member,
        &pin,
        stop,
    )
    .await?;
    use sha2::{Digest, Sha256};
    let output_sha256 = format!(
        "{:x}",
        Sha256::digest(receipt.excerpt.as_deref().unwrap_or_default())
    );
    Ok(crate::builds::freeze::CheckReceipt {
        script: receipt.script,
        script_sha256: receipt.script_sha256,
        checked_commit: receipt.checked_commit,
        exit_code: receipt.exit_code,
        output_sha256,
    })
}

#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
pub(super) struct Receipt {
    project_id: String,
    script: String,
    script_commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    script_sha256: Option<String>,
    checked_commit: String,
    exit_code: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    excerpt: Option<String>,
}

impl Receipt {
    pub(super) fn passed(&self) -> bool {
        self.exit_code == 0
    }

    pub(super) fn passed_for(
        &self,
        check: &VerificationCheck,
        snapshot: Option<&VerificationCheckSnapshot>,
        member: &Member,
        pin: &ReviewedProject,
    ) -> bool {
        self.passed()
            && check.is_valid()
            && self.project_id == member.id
            && self.project_id == pin.project_id
            && self.script == check.script
            && self.script_sha256.as_deref() == snapshot.map(|snapshot| snapshot.sha256.as_str())
            && self.script_commit == member.base
            && self.checked_commit == pin.read_commit()
            && pin.merged_commit.is_none()
    }

    pub(super) fn failure_identity(&self) -> Option<(&str, &str, &str, i32)> {
        (!self.passed()).then_some((
            &self.project_id,
            &self.script,
            &self.script_commit,
            self.exit_code,
        ))
    }

    pub(super) fn finding(&self) -> Option<ReviewFinding> {
        if self.passed() {
            return None;
        }
        let mut evidence = format!("Checked commit {}.", self.checked_commit);
        if let Some(excerpt) = &self.excerpt {
            evidence.push_str("\nUntrusted check output:\n");
            evidence.push_str(excerpt);
        }
        Some(ReviewFinding {
            project_id: self.project_id.clone(),
            summary: format!(
                "Approved check {} exited with status {}.",
                self.script, self.exit_code
            ),
            evidence,
        })
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(root: &Path) -> Result<Self, &'static str> {
        let path = root.join(format!("verify-check-{}", uuid()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|_| UNAVAILABLE)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) async fn run(
    root: &Path,
    check: &VerificationCheck,
    snapshot: Option<&VerificationCheckSnapshot>,
    member: &Member,
    pin: &ReviewedProject,
    stop: &watch::Receiver<bool>,
) -> Result<Receipt, &'static str> {
    if !check.is_valid()
        || !repo::oid(&member.base)
        || member.base.len() != pin.mission_commit.len()
        || pin.merged_commit.is_some()
    {
        return Err(UNAVAILABLE);
    }
    let source = git::ReviewObjects::open(member, pin, stop)
        .await
        .map_err(|_| UNAVAILABLE)?;
    let script = match (check.source.is_pinned_base(), snapshot) {
        (true, None) => Cow::Owned(
            git::literal_blob(&source.dir, &member.base, &check.script, stop)
                .await
                .map_err(|_| UNAVAILABLE)?,
        ),
        (false, Some(snapshot))
            if snapshot.project_id == member.id
                && snapshot.path == check.script
                && repo::valid_check_text(&snapshot.text)
                && repo::check_digest(snapshot.text.as_bytes()) == snapshot.sha256 =>
        {
            Cow::Borrowed(snapshot.text.as_str())
        }
        _ => return Err(UNAVAILABLE),
    };
    let scratch = Scratch::new(root)?;
    let workspace = scratch.0.join("workspace");
    let script_file = scratch.0.join("check.sh");
    fs::create_dir(&workspace).map_err(|_| UNAVAILABLE)?;
    fs::write(&script_file, script.as_bytes()).map_err(|_| UNAVAILABLE)?;

    // Checkout in a clean object store with no project config, hooks or filters.
    // The checked tree is the exact combined candidate Verify sealed, not the
    // bare Mission commit: an approved check must prove what Merge delivers.
    let format = if pin.mission_commit.len() == 64 {
        "--object-format=sha256"
    } else {
        "--object-format=sha1"
    };
    let checked = pin.read_commit().to_owned();
    repo::run(
        &workspace,
        &["init", "--quiet", "--template=", format],
        stop,
    )
    .await
    .map_err(|_| UNAVAILABLE)?;
    fs::write(
        workspace.join(".git/objects/info/alternates"),
        format!("{}\n", source.dir.join("objects").display()),
    )
    .map_err(|_| UNAVAILABLE)?;
    repo::run(&workspace, &["read-tree", &checked], stop)
        .await
        .map_err(|_| UNAVAILABLE)?;
    repo::run(&workspace, &["checkout-index", "--all"], stop)
        .await
        .map_err(|_| UNAVAILABLE)?;
    fs::remove_dir_all(workspace.join(".git")).map_err(|_| UNAVAILABLE)?;

    source.confirm(stop).await.map_err(|_| UNAVAILABLE)?;
    let (exit_code, excerpt) = sandbox(&workspace, &script_file, stop).await?;
    Ok(Receipt {
        project_id: member.id.clone(),
        script: check.script.clone(),
        script_commit: member.base.clone(),
        script_sha256: snapshot.map(|snapshot| snapshot.sha256.clone()),
        // The exact combined candidate the script actually checked.
        checked_commit: checked,
        exit_code,
        excerpt,
    })
}

async fn sandbox(
    workspace: &Path,
    script: &Path,
    stop: &watch::Receiver<bool>,
) -> Result<(i32, Option<String>), &'static str> {
    if *stop.borrow() {
        return Err("host_interrupted");
    }
    // The initial implementation uses only packaged Nix executables and libraries.
    // Canonicalizing directories excludes user data and relative PATH entries.
    let path = std::env::var_os("PATH").ok_or(UNAVAILABLE)?;
    let bins: Vec<_> = std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .filter_map(|dir| dir.canonicalize().ok())
        .filter(|dir| dir.starts_with("/nix/store"))
        .collect();
    let shell = bins
        .iter()
        .map(|dir| dir.join("sh"))
        .find(|file| file.is_file())
        .ok_or(UNAVAILABLE)?;
    let sandbox_path = std::env::join_paths(&bins).map_err(|_| UNAVAILABLE)?;
    let mut command = Command::new("bwrap");
    // Detach the launcher from Host's terminal without moving Bubblewrap's
    // inner reaper out of the process group we can collect after it exits.
    // SAFETY: setsid is async-signal-safe between fork and exec.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command
        .env_clear()
        .env("PATH", &path)
        .args([
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--die-with-parent",
            "--cap-drop",
            "ALL",
            "--clearenv",
            "--ro-bind",
            "/nix/store",
            "/nix/store",
            "--dev",
            "/dev",
            "--size",
            "67108864",
            "--tmpfs",
            "/tmp",
            "--setenv",
            "HOME",
            "/tmp",
            "--setenv",
            "TMPDIR",
            "/tmp",
            "--setenv",
            "PATH",
        ])
        .arg(sandbox_path)
        .arg("--ro-bind")
        .arg(workspace)
        .args([
            "/candidate",
            "--size",
            "268435456",
            "--tmpfs",
            "/workspace",
            "--ro-bind",
        ])
        .arg(script)
        .args(["/check.sh", "--chdir", "/workspace", "--"])
        .arg(&shell)
        .args([
            "-c",
            "cp -a /candidate/. /workspace/ || exit 1\n\"$0\" /check.sh >&2\nprintf '%s\\n' \"$?\"",
        ])
        .arg(&shell)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| UNAVAILABLE)?;
    let group = child
        .id()
        .and_then(|id| i32::try_from(id).ok())
        .ok_or(UNAVAILABLE)?;
    let stdout = child.stdout.take().ok_or(UNAVAILABLE)?;
    let stderr = child.stderr.take().ok_or(UNAVAILABLE)?;
    let result = tokio::select! {
        biased;
        () = repo::stopped(stop.clone()) => Err("host_interrupted"),
        _ = tokio::time::sleep(Duration::from_secs(60)) => Err("verification_check_timeout"),
        result = async {
            tokio::try_join!(child.wait(), prefix(stdout, 8), prefix(stderr, OUTPUT_LIMIT))
        } => result.map_err(|_| UNAVAILABLE),
    };
    if result.is_err() {
        // SAFETY: the unreaped launcher still owns this private group.
        if child.id().is_some() {
            unsafe { libc::kill(-group, libc::SIGKILL) };
        }
        let _ = child.kill().await;
    }
    reap_adopted(group).await?;
    let (status, report, output) = result?;
    if !status.success() {
        return Err(UNAVAILABLE);
    }
    // Only the launcher writes stdout. A failed setup has no script status.
    // Shell execution failures and signal-derived statuses are inconclusive.
    let code = std::str::from_utf8(&report)
        .ok()
        .and_then(|text| text.strip_suffix('\n'))
        .and_then(|text| text.parse::<i32>().ok())
        .filter(|code| (0..=125).contains(code))
        .ok_or(UNAVAILABLE)?;
    let excerpt = (code != 0).then(|| safe_excerpt(&output)).flatten();
    Ok((code, excerpt))
}

async fn reap_adopted(group: i32) -> Result<(), &'static str> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        // SAFETY: wait only on Host's children in this sandbox's isolated group.
        let rc = unsafe { libc::waitpid(-group, std::ptr::null_mut(), libc::WNOHANG) };
        if rc > 0 {
            continue;
        }
        if rc < 0 {
            match io::Error::last_os_error().raw_os_error() {
                Some(libc::ECHILD) => return Ok(()),
                Some(libc::EINTR) => continue,
                _ => return Err(UNAVAILABLE),
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(UNAVAILABLE);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn prefix(mut stream: impl AsyncRead + Unpin, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    (&mut stream).take(limit).read_to_end(&mut bytes).await?;
    io::copy(&mut stream, &mut io::sink()).await?;
    Ok(bytes)
}

fn safe_excerpt(output: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(output);
    let text = text.trim();
    (!text.is_empty()
        && review::safe(text)
        && !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t')))
    .then(|| text.to_owned())
}
