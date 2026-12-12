//! Integration fixtures exercise only the public synchronous reader.
use std::{
    env, fs,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, PermissionsExt, symlink},
    },
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use sakti_mission_diff::{
    ChangeContent, ChangeKind, Changes, DiffError, FileChange, Limits, MissionDiff,
    WorktreeIdentity, read_diff,
};

fn limits() -> Limits {
    Limits {
        max_entries: 100,
        max_patch_bytes_per_file: 8192,
        max_total_patch_bytes: 65536,
        timeout: Duration::from_secs(15),
    }
}

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(root)
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "user.name=Fixture",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
    String::from_utf8(out.stdout).unwrap().trim_end().into()
}

struct Repo {
    dir: PathBuf,
    main: PathBuf,
    mission: PathBuf,
    identity: WorktreeIdentity,
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Repo {
    fn new() -> Self {
        Self::with_format("sha1")
    }

    fn with_format(format: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = env::temp_dir().canonicalize().unwrap().join(format!(
            "mission-diff-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let main = dir.join("original");
        let mission = dir.join("mission");
        fs::create_dir(&main).unwrap();
        git(
            &main,
            &["init", "-b", "main", &format!("--object-format={format}")],
        );
        fs::write(main.join(".gitignore"), "*.ignored\n").unwrap();
        fs::write(main.join("tracked"), "base\n").unwrap();
        fs::write(main.join("remove"), "old\n").unwrap();
        git(&main, &["add", "."]);
        git(&main, &["commit", "-m", "base"]);
        git(&main, &["worktree", "add", "-b", "mission", "../mission"]);
        let identity = record(&dir, git(&main, &["rev-parse", "HEAD"]));
        Self {
            dir,
            main,
            mission,
            identity,
        }
    }

    fn read(&self) -> MissionDiff {
        read_diff(&self.identity, limits()).unwrap()
    }

    fn write(&self, path: &str, text: &str) {
        fs::write(self.mission.join(path), text).unwrap();
    }
}

fn record(dir: &Path, base: String) -> WorktreeIdentity {
    let root = dir.join("mission");
    let meta = root.metadata().unwrap();
    WorktreeIdentity {
        canonical_root: root,
        canonical_common_dir: dir.join("original/.git"),
        device: meta.dev(),
        inode: meta.ino(),
        expected_ref: "refs/heads/mission".into(),
        build_base_commit: base,
    }
}

fn sections(diff: &MissionDiff) -> [&Changes; 4] {
    [
        &diff.integrated,
        &diff.staged,
        &diff.unstaged,
        &diff.untracked,
    ]
}

fn assert_clean(diff: &MissionDiff) {
    assert_eq!(diff.head_commit, diff.base_commit);
    for section in sections(diff) {
        assert!(!section.incomplete);
        assert!(section.entries.is_empty());
    }
}

#[test]
fn verified_clean_worktree_returns_four_complete_empty_lists() {
    let repo = Repo::new();
    assert_clean(&repo.read());
}

fn file<'a>(section: &'a Changes, name: &str) -> &'a FileChange {
    section
        .entries
        .iter()
        .find(|f| f.path == Path::new(name))
        .unwrap()
}

fn text(file: &FileChange) -> (&str, bool) {
    let ChangeContent::Text { patch, truncated } = &file.content else {
        panic!("expected text for {:?}", file.path);
    };
    (patch, *truncated)
}

#[test]
fn pinned_base_and_distinct_versions_survive_target_advance() {
    let repo = Repo::new();
    repo.write("tracked", "integrated\n");
    git(&repo.mission, &["commit", "-am", "integrate"]);
    repo.write("tracked", "staged\n");
    git(&repo.mission, &["add", "tracked"]);
    repo.write("tracked", "unstaged\n");
    fs::remove_file(repo.mission.join("remove")).unwrap();
    repo.write("new", "local\n");
    repo.write("private.ignored", "omit\n");
    fs::write(repo.main.join("remove"), "unrelated change\n").unwrap();
    git(&repo.main, &["commit", "-am", "move target"]);

    let diff = repo.read();
    assert_eq!(diff.base_commit, repo.identity.build_base_commit);
    assert_eq!(diff.head_commit, git(&repo.mission, &["rev-parse", "HEAD"]));
    assert_eq!(sections(&diff).map(|s| s.entries.len()), [1, 1, 2, 1]);
    for (changes, expected) in [
        (&diff.integrated, "-base\n+integrated"),
        (&diff.staged, "-integrated\n+staged"),
        (&diff.unstaged, "-staged\n+unstaged"),
    ] {
        let edit = file(changes, "tracked");
        assert_eq!(edit.kind, ChangeKind::Modified);
        let (patch, clipped) = text(edit);
        assert!(!clipped && patch.contains(expected), "{patch:?}");
    }
    assert_eq!(file(&diff.unstaged, "remove").kind, ChangeKind::Deleted);
    let added = file(&diff.untracked, "new");
    assert_eq!(added.kind, ChangeKind::Added);
    assert!(text(added).0.contains("+local\n"));
}

#[test]
fn worker_only_enters_integrated_after_real_integration() {
    let repo = Repo::new();
    let worker = repo.dir.join("worker");
    git(
        &repo.mission,
        &["worktree", "add", "-b", "worker", "../worker"],
    );
    fs::write(worker.join("tracked"), "worker\n").unwrap();
    git(&worker, &["commit", "-am", "worker result"]);
    fs::write(worker.join("private"), "not committed\n").unwrap();
    assert_clean(&repo.read());
    git(&repo.mission, &["merge", "--ff-only", "worker"]);
    let diff = repo.read();
    assert_eq!(sections(&diff).map(|s| s.entries.len()), [1, 0, 0, 0]);
    assert!(
        text(file(&diff.integrated, "tracked"))
            .0
            .contains("+worker")
    );
}

#[test]
fn sha256_commit_ids_are_not_abbreviated() {
    let repo = Repo::with_format("sha256");
    assert_eq!(repo.identity.build_base_commit.len(), 64);
    assert_clean(&repo.read());
}

#[test]
fn rename_is_delete_plus_add() {
    let repo = Repo::new();
    git(&repo.mission, &["mv", "tracked", "renamed"]);
    let staged = repo.read().staged;
    assert_eq!(staged.entries.len(), 2);
    assert_eq!(file(&staged, "tracked").kind, ChangeKind::Deleted);
    assert_eq!(file(&staged, "renamed").kind, ChangeKind::Added);
}

#[test]
fn literal_unix_names_survive_and_sort_by_bytes() {
    use std::ffi::OsString;
    let repo = Repo::new();
    let mut names = vec![
        b":(glob)*".to_vec(),
        b"-option".to_vec(),
        b"new\nline\twith space".to_vec(),
        b"odd\xff".to_vec(),
        b"ordinary".to_vec(),
    ];
    for name in &names {
        let path = OsString::from_vec(name.clone());
        fs::write(repo.mission.join(path), "literal\n").unwrap();
    }
    names.sort();
    let check = |changes: &Changes| {
        let actual: Vec<_> = changes
            .entries
            .iter()
            .map(|c| c.path.as_os_str().as_bytes().to_vec())
            .collect();
        assert_eq!(actual, names);
        for change in &changes.entries {
            let (patch, clipped) = text(change);
            assert!(!clipped);
            assert_eq!(patch.matches("+literal\n").count(), 1);
        }
    };
    check(&repo.read().untracked);
    git(&repo.mission, &["add", "."]);
    check(&repo.read().staged);
}

#[test]
fn binaries_listed_without_payload_even_with_zero_text_budget() {
    let repo = Repo::new();
    repo.write("tracked", "classified\0bytes");
    git(&repo.mission, &["add", "."]);
    repo.write("tracked", "again\0bytes");
    repo.write("new", "\0binary");
    let mut budget = limits();
    budget.max_total_patch_bytes = 0;
    let diff = read_diff(&repo.identity, budget).unwrap();
    for section in [&diff.staged, &diff.unstaged, &diff.untracked] {
        assert_eq!(section.entries.len(), 1);
        assert_eq!(section.entries[0].content, ChangeContent::Binary);
    }
}

#[test]
fn truncation_keeps_utf8_prefix_and_shares_budget_across_sections() {
    let repo = Repo::new();
    repo.write("tracked", &"λ".repeat(1000));
    git(&repo.mission, &["add", "."]);
    repo.write("new", &"🦀".repeat(1000));
    let full = repo.read();
    let original = text(file(&full.staged, "tracked")).0;
    let split_at = original.find('λ').unwrap();
    let mut budget = limits();
    budget.max_patch_bytes_per_file = split_at + 1;
    budget.max_total_patch_bytes = split_at + 7;
    let diff = read_diff(&repo.identity, budget).unwrap();
    let staged = text(file(&diff.staged, "tracked"));
    let untracked = text(file(&diff.untracked, "new"));
    assert_eq!(staged, (&original[..split_at], true));
    assert_eq!(untracked, ("diff --", true));
    budget.max_total_patch_bytes = 0;
    let no_text = read_diff(&repo.identity, budget).unwrap();
    assert_eq!(text(file(&no_text.staged, "tracked")), ("", true));
    assert_eq!(text(file(&no_text.untracked, "new")), ("", true));
}

#[test]
fn global_entry_limit_marks_only_omitted_lists_in_section_order() {
    let repo = Repo::new();
    repo.write("tracked", "integrated\n");
    git(&repo.mission, &["commit", "-am", "integrate"]);
    repo.write("tracked", "staged\n");
    git(&repo.mission, &["add", "."]);
    repo.write("tracked", "local\n");
    repo.write("new", "untracked\n");
    for count in 0..=4 {
        let mut budget = limits();
        budget.max_entries = count;
        let diff = read_diff(&repo.identity, budget).unwrap();
        for (position, section) in sections(&diff).into_iter().enumerate() {
            assert_eq!(section.entries.len(), usize::from(position < count));
            assert_eq!(section.incomplete, position >= count);
        }
    }
}

fn unavailable(identity: &WorktreeIdentity) {
    assert_eq!(
        read_diff(identity, limits()),
        Err(DiffError::WorktreeUnavailable)
    );
}

#[test]
fn missing_then_replaced_directory_is_not_a_clean_read() {
    let repo = Repo::new();
    let moved = repo.dir.join("moved");
    fs::rename(&repo.mission, &moved).unwrap();
    unavailable(&repo.identity);
    fs::create_dir(&repo.mission).unwrap();
    fs::copy(moved.join(".git"), repo.mission.join(".git")).unwrap();
    unavailable(&repo.identity);
}

#[test]
fn mismatched_common_directory_or_device_is_unavailable() {
    let repo = Repo::new();
    let mut wrong = repo.identity.clone();
    wrong.canonical_common_dir.clone_from(&repo.main);
    unavailable(&wrong);
    let mut wrong = repo.identity.clone();
    wrong.device ^= 1;
    unavailable(&wrong);
}

#[test]
fn symlink_alias_is_not_the_recorded_canonical_root() {
    let repo = Repo::new();
    let mut alias = repo.identity.clone();
    alias.canonical_root = repo.dir.join("alias");
    symlink(&repo.mission, &alias.canonical_root).unwrap();
    unavailable(&alias);
}

#[test]
fn wrong_branch_and_detached_head_are_unavailable_even_at_same_commit() {
    let repo = Repo::new();
    git(&repo.mission, &["switch", "-c", "different"]);
    unavailable(&repo.identity);
    git(&repo.mission, &["switch", "--detach"]);
    unavailable(&repo.identity);
}

#[test]
fn base_must_be_a_full_existing_commit_not_a_ref_tree_or_tag() {
    let repo = Repo::new();
    git(&repo.mission, &["tag", "-a", "label", "-m", "tag"]);
    for base in [
        "HEAD".to_owned(),
        repo.identity.build_base_commit[..12].to_owned(),
        "f".repeat(40),
        git(&repo.mission, &["rev-parse", "HEAD^{tree}"]),
        git(&repo.mission, &["rev-parse", "label"]),
    ] {
        let mut wrong = repo.identity.clone();
        wrong.build_base_commit = base;
        assert_eq!(read_diff(&wrong, limits()), Err(DiffError::BaseUnavailable));
    }
}

#[test]
fn no_symlink_target_is_rendered() {
    let repo = Repo::new();
    let secret = repo.dir.join("outside");
    fs::write(&secret, "not part of the repository").unwrap();
    symlink(&secret, repo.mission.join("link")).unwrap();
    symlink(&repo.main, repo.mission.join("tree-link")).unwrap();
    fs::remove_file(repo.mission.join("tracked")).unwrap();
    symlink(&secret, repo.mission.join("tracked")).unwrap();
    let diff = repo.read();
    let edit = file(&diff.unstaged, "tracked");
    assert_eq!(edit.kind, ChangeKind::TypeChanged);
    assert_eq!(edit.content, ChangeContent::Unavailable);
    assert_eq!(diff.untracked.entries.len(), 2);
    for item in diff.untracked.entries {
        assert_eq!(item.content, ChangeContent::Unavailable);
    }
}

#[test]
fn gitlink_is_one_parent_entry_not_nested_contents() {
    let repo = Repo::new();
    let oid = &repo.identity.build_base_commit;
    git(
        &repo.mission,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{oid},nested"),
        ],
    );
    fs::create_dir(repo.mission.join("nested")).unwrap();
    repo.write("nested/private", "do not recurse");
    let diff = repo.read();
    assert_eq!(diff.staged.entries.len(), 1);
    let link = file(&diff.staged, "nested");
    assert_eq!(link.kind, ChangeKind::Added);
    assert_eq!(link.content, ChangeContent::Unavailable);
    assert!(diff.untracked.entries.is_empty());
}

#[derive(Debug, PartialEq, Eq)]
struct Preserved {
    refs: String,
    index: Vec<u8>,
    index_stat: (u64, i64, i64),
    files: Vec<(PathBuf, Vec<u8>)>,
}

fn snapshot(repo: &Repo) -> Preserved {
    let index = git(
        &repo.mission,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    );
    let stat = fs::metadata(&index).unwrap();
    let mut files = Vec::new();
    for dir in [&repo.main, &repo.mission] {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                files.push((path.clone(), fs::read(&path).unwrap()));
            }
        }
    }
    files.sort();
    Preserved {
        refs: git(&repo.main, &["show-ref"]),
        index: fs::read(index).unwrap(),
        index_stat: (stat.ino(), stat.mtime(), stat.mtime_nsec()),
        files,
    }
}

#[test]
fn success_suppresses_diff_helpers_and_preserves_refs_index_and_files() {
    let repo = Repo::new();
    repo.write("tracked", "dirty\n");
    repo.write(".gitattributes", "tracked diff=custom\n");
    let helper = "touch unexpected; exit 1";
    for key in ["diff.external", "diff.custom.textconv", "core.fsmonitor"] {
        git(&repo.mission, &["config", key, helper]);
    }
    let before = snapshot(&repo);
    let diff = repo.read();
    assert!(text(file(&diff.unstaged, "tracked")).0.contains("+dirty"));
    assert_eq!(snapshot(&repo), before);
}

#[test]
fn clean_filters_are_not_executed() {
    let repo = Repo::new();
    repo.write(".gitattributes", "tracked filter=custom\n");
    repo.write("tracked", "dirty\n");
    git(
        &repo.mission,
        &["config", "filter.custom.clean", "touch unexpected"],
    );
    let before = snapshot(&repo);
    assert_eq!(
        read_diff(&repo.identity, limits()),
        Err(DiffError::GitFailed)
    );
    assert_eq!(snapshot(&repo), before);
}

#[test]
fn zero_deadline_is_invalid() {
    let repo = Repo::new();
    let mut budget = limits();
    budget.timeout = Duration::ZERO;
    assert_eq!(
        read_diff(&repo.identity, budget),
        Err(DiffError::InvalidInput)
    );
}

// Use a subprocess so tests never mutate the shared harness environment. The
// shim runs real Git except at a named boundary, after the initial observations.
// Its PATH drops the temporary first directory before forwarding the call.
fn at_git_boundary(action: &str, script: &str, preserve: bool) {
    let repo = Repo::new();
    repo.write("tracked", "before\n");
    repo.write("new", "before\n");
    let bin = repo.dir.join("bin");
    fs::create_dir(&bin).unwrap();
    let wrapper = bin.join("git");
    let source = format!("#!/bin/sh\nPATH=${{PATH#*:}}\nexport PATH\n{script}\nexec git \"$@\"\n");
    fs::write(&wrapper, source).unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let original = env::var_os("PATH").unwrap();
    let path = env::join_paths(std::iter::once(bin).chain(env::split_paths(&original))).unwrap();
    let before = snapshot(&repo);
    let result = Command::new(env::current_exe().unwrap())
        .current_dir(&repo.dir)
        .args(["--ignored", "--exact", "boundary_child", "--nocapture"])
        .env("PATH", path)
        .env("SAKTI_TEST_DIFF_ACTION", action)
        .env("SAKTI_TEST_DIFF_BASE", &repo.identity.build_base_commit)
        .env("GIT_DIR", "not-a-repository")
        .env("GIT_INDEX_FILE", "not-an-index")
        .env("GIT_EXTERNAL_DIFF", "exit 9")
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert!(repo.dir.join("ran").exists(), "child test was not selected");
    if preserve {
        assert_eq!(snapshot(&repo), before);
    }
    if matches!(action, "tracked" | "new") {
        assert_eq!(fs::read(repo.mission.join(action)).unwrap(), b"after!\n");
    }
}

#[test]
#[ignore = "invoked in isolated subprocesses by the boundary fixtures"]
fn boundary_child() {
    let action = env::var("SAKTI_TEST_DIFF_ACTION").unwrap();
    let dir = env::current_dir().unwrap();
    let identity = record(&dir, env::var("SAKTI_TEST_DIFF_BASE").unwrap());
    let mut budget = limits();
    if action == "timeout" {
        budget.timeout = Duration::from_millis(250);
    }
    let start = Instant::now();
    let result = read_diff(&identity, budget);
    match action.as_str() {
        "tracked" | "new" | "index" | "head" => {
            assert_eq!(result, Err(DiffError::ChangedDuringRead));
        }
        "timeout" => {
            assert_eq!(result, Err(DiffError::TimedOut));
            assert!(start.elapsed() < Duration::from_secs(3));
        }
        "failure" => {
            assert_eq!(result, Err(DiffError::GitFailed));
            assert_eq!(result.unwrap_err().to_string(), "GitFailed");
        }
        "flood" => {
            let report = result.unwrap();
            assert!(report.untracked.entries.is_empty());
            assert!(report.untracked.incomplete);
        }
        _ => panic!("unknown boundary"),
    }
    fs::write(dir.join("ran"), "").unwrap();
}

#[test]
fn detects_same_status_same_length_tracked_rewrite() {
    at_git_boundary(
        "tracked",
        r#"case " $* " in *" --patch "*) printf 'after!\n' > tracked;; esac"#,
        false,
    );
}

#[test]
fn detects_same_status_same_length_untracked_rewrite() {
    at_git_boundary(
        "new",
        r#"case " $* " in *" --patch "*) printf 'after!\n' > new;; esac"#,
        false,
    );
}

#[test]
fn detects_replaced_index() {
    at_git_boundary(
        "index",
        r#"case " $* " in *" --patch "*) git add tracked;; esac"#,
        false,
    );
}

#[test]
fn detects_head_advance() {
    at_git_boundary(
        "head",
        r#"case " $* " in *" --patch "*) git -c user.name=t -c user.email=t@example.invalid commit --allow-empty -qm advance;; esac"#,
        false,
    );
}

#[test]
fn deadline_includes_inherited_pipes_and_preserves_state() {
    at_git_boundary("timeout", "sleep 15 & exit 0", true);
}

#[test]
fn failed_command_is_sanitized_and_preserves_state() {
    at_git_boundary(
        "failure",
        r#"case " $* " in *" --patch "*) echo "$PWD/private" >&2; exit 23;; esac"#,
        true,
    );
}

#[test]
fn oversized_unterminated_listing_is_incomplete_not_clean() {
    at_git_boundary(
        "flood",
        r#"case " $* " in *" --others "*) head -c 5000000 /dev/zero | tr '\000' x; exit 0;; esac"#,
        true,
    );
}
