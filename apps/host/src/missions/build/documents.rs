//! Approved specification documents: the only file content Build may commit.
//!
//! The reviewed snapshot stored next to the approved revision is authoritative.
//! Preparation builds its commit in an alternate index from that snapshot, so a
//! user's staged or dirty work in either repository keeps its exact state and
//! no unapproved path can reach a Mission branch commit.
use super::{
    DB, Res,
    git::{self, G, Stop},
};
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::BuildPreparationError as E;
use std::{collections::BTreeMap, fs, io::Write as _, os::unix::fs::PermissionsExt, path::Path};

/// One reviewed document for one Project, pinned by content digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Document {
    pub path: String,
    pub sha256: String,
    pub content: String,
    executable: bool,
}

/// Reviewed documents grouped by Project, ordered by reference ordinal.
pub(super) type Projects = BTreeMap<String, Vec<Document>>;

const DOCUMENTS: &str = "
    SELECT json_extract(metadata_json,'$.source.project_id'),
           json_extract(metadata_json,'$.source.path'),
           sha256, content
      FROM specify_revision_references
     WHERE mission_id=? AND revision=?
       AND json_extract(metadata_json,'$.source.kind')='project'
       AND json_extract(metadata_json,'$.version.kind')='snapshot'
     ORDER BY ordinal";

/// Read the approved revision's live-worktree Project snapshots.
///
/// Only a snapshot of the reviewed worktree content may join a Build base. A
/// Git-pinned source is historical evidence read from an older commit; it is
/// never materialized as a new file, and a Task or inline source has no path.
/// A database without the reference table, or a revision with no such source,
/// yields no commit.
pub(super) async fn approved(
    db: &mut SqliteConnection,
    mission: &str,
    revision: u32,
) -> Res<Projects> {
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='specify_revision_references')",
    )
    .fetch_one(&mut *db)
    .await?
    {
        return Ok(Projects::new());
    }
    let rows: Vec<(Option<String>, Option<String>, String, String)> = sqlx::query_as(DOCUMENTS)
        .bind(mission)
        .bind(revision)
        .fetch_all(db)
        .await?;
    let mut projects = Projects::new();
    for (project, path, sha256, content) in rows {
        let (Some(project), Some(path)) = (project, path) else {
            return Err(DB);
        };
        let document = Document {
            path,
            sha256,
            content,
            executable: false,
        };
        if !document.valid() {
            return Err(DB);
        }
        let list = projects.entry(project).or_default();
        match list.iter().find(|item| item.path == document.path) {
            // Two references to one path may agree; a disagreement is unrepresentable.
            Some(existing) if existing != &document => return Err(DB),
            Some(_) => {}
            None => list.push(document),
        }
    }
    Ok(projects)
}

/// If review selected specific Project files, include the separately reviewed
/// Mission check in that same commit so preparation leaves a clean worktree.
pub(super) async fn include_verification_check(
    db: &mut SqliteConnection,
    mission: &str,
    revision: u32,
    project: &str,
    tree: &Path,
    stamp: &str,
    documents: &mut Vec<Document>,
) -> G<()> {
    if documents.is_empty() {
        return Ok(());
    }
    let content: String = sqlx::query_scalar(
        "SELECT content FROM specify_revisions WHERE mission_id=? AND revision=?",
    )
    .bind(mission)
    .bind(revision)
    .fetch_one(&mut *db)
    .await
    .map_err(|_| E::WorktreeChanged)?;
    let content: sakti_protocol::SpecificationContent =
        serde_json::from_str(&content).map_err(|_| E::WorktreeChanged)?;
    let Some(check) = content
        .verification_check
        .filter(|check| !check.source.is_pinned_base())
    else {
        return Ok(());
    };
    let snapshot = git::reviewed_check_snapshot(db, mission, revision, project, &check)
        .await
        .map_err(|_| E::WorktreeChanged)?;
    git::confirm_worktree_check(tree, stamp, &check, &snapshot.sha256)
        .map_err(|_| E::WorktreeChanged)?;
    let executable = fs::symlink_metadata(tree.join(&check.script))
        .map_err(|_| E::WorktreeChanged)?
        .permissions()
        .mode()
        & 0o100
        != 0;
    if let Some(document) = documents
        .iter_mut()
        .find(|document| document.path == snapshot.path)
    {
        if document.sha256 != snapshot.sha256 {
            return Err(E::WorktreeChanged);
        }
        document.executable = executable;
    } else {
        documents.push(Document {
            path: snapshot.path,
            sha256: snapshot.sha256,
            content: snapshot.text,
            executable,
        });
    }
    Ok(())
}

impl Document {
    /// A portable repository-relative path and a self-consistent content digest.
    fn valid(&self) -> bool {
        self.sha256.len() == 64
            && self
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && self.content.len() <= 64 * 1024
            && !self.content.contains('\0')
            && self.path.len() <= 512
            && self.path.split('/').all(|part| {
                !part.is_empty()
                    && !part.starts_with('.')
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            })
            && digest(&self.content) == self.sha256
    }
}

/// Re-check the reviewed snapshot against the Project's live worktree.
///
/// The stored content is what gets committed, so this proves the user is still
/// approving the same files rather than silently committing an edit made after
/// review. Run before approval and again at the side-effect boundary.
pub(super) fn current(root: &Path, documents: &[Document]) -> G<()> {
    for document in documents {
        if !document.valid() {
            return Err(E::WorktreeChanged);
        }
        let target = root.join(&document.path);
        let meta = fs::symlink_metadata(&target).map_err(|_| E::ProjectUnavailable)?;
        if !meta.is_file() {
            return Err(E::WorktreeChanged);
        }
        let bytes = fs::read(&target).map_err(|_| E::WorktreeChanged)?;
        if digest_bytes(&bytes) != document.sha256 {
            return Err(E::WorktreeChanged);
        }
    }
    Ok(())
}

fn digest(text: &str) -> String {
    digest_bytes(text.as_bytes())
}

fn digest_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

fn oid(raw: Vec<u8>) -> G<String> {
    let text = std::str::from_utf8(&raw)
        .map_err(|_| E::GitFailed)?
        .strip_suffix('\n')
        .ok_or(E::GitFailed)?;
    if git::oid(text) {
        Ok(text.to_owned())
    } else {
        Err(E::GitFailed)
    }
}

/// Build the Mission-branch commit that adds exactly these documents.
///
/// Reads no working tree file and writes no index entry: the approved snapshot
/// is hashed straight into the object database. Returns `base` when the
/// documents are already committed there, so an empty commit is skipped.
pub(super) async fn commit(
    scratch: &Path,
    tree: &Path,
    base: &str,
    documents: &[Document],
    stop: &Stop,
) -> G<String> {
    if documents.is_empty() || !git::oid(base) {
        return if documents.is_empty() {
            Ok(base.to_owned())
        } else {
            Err(E::WorktreeChanged)
        };
    }
    git::no_filters(tree, stop).await?;
    let tmp = tempfile::Builder::new()
        .prefix("approved-index-")
        .tempdir_in(scratch)
        .map_err(|_| E::GitFailed)?;
    let index = tmp.path().join("index");
    git::indexed(tree, &["read-tree", base], stop, &index).await?;
    for document in documents {
        if !document.valid() {
            return Err(E::WorktreeChanged);
        }
        let blob = git::indexed_stdin(
            tree,
            &["hash-object", "-w", "--stdin"],
            stop,
            &index,
            Some(document.content.as_bytes()),
        )
        .await?;
        let blob = oid(blob)?;
        let mode = if document.executable {
            "100755"
        } else {
            "100644"
        };
        git::indexed(
            tree,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("{mode},{blob},{}", document.path),
            ],
            stop,
            &index,
        )
        .await?;
    }
    let staged = oid(git::indexed(tree, &["write-tree"], stop, &index).await?)?;
    let base_tree = git::text(
        tree,
        &["rev-parse", "--verify", &format!("{base}^{{tree}}")],
        stop,
    )
    .await?;
    if staged == base_tree {
        return Ok(base.to_owned());
    }
    oid(git::indexed(
        tree,
        &[
            "-c",
            "commit.gpgSign=false",
            "commit-tree",
            &staged,
            "-p",
            base,
            "-m",
            "Approved specification documents",
        ],
        stop,
        &index,
    )
    .await?)
}

/// Write the approved snapshot into a Build worktree before its branch moves.
///
/// Only these paths are created or replaced. Every other file in the worktree
/// keeps its content, including an unapproved edit or a user's own new file.
pub(super) async fn materialize(tree: &Path, documents: &[Document], stop: &Stop) -> G<()> {
    for document in documents {
        if *stop.borrow() {
            return Err(E::HostInterrupted);
        }
        if !document.valid() {
            return Err(E::WorktreeChanged);
        }
        let target = tree.join(&document.path);
        let parent = target.parent().ok_or(E::WorktreeChanged)?;
        if !parent.starts_with(tree) {
            return Err(E::WorktreeChanged);
        }
        if fs::read(&target).is_ok_and(|bytes| bytes.as_slice() == document.content.as_bytes()) {
            continue;
        }
        if fs::symlink_metadata(&target).is_ok_and(|meta| meta.is_symlink() || !meta.is_file()) {
            return Err(E::WorktreeChanged);
        }
        fs::create_dir_all(parent).map_err(|_| E::WorktreeChanged)?;
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| E::GitFailed)?;
        file.write_all(document.content.as_bytes())
            .map_err(|_| E::GitFailed)?;
        file.as_file().sync_all().map_err(|_| E::GitFailed)?;
        file.persist(&target).map_err(|_| E::WorktreeChanged)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsStr, process::Command};

    /// A disposable local repository with a committed base, one staged entry and
    /// one untracked file, so an approved-document commit must prove it left both
    /// alone.
    fn repo() -> (tempfile::TempDir, std::path::PathBuf, String) {
        let dir = tempfile::Builder::new()
            .prefix("approved-documents-")
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        for args in [
            vec!["init", "-q", "--initial-branch=main"],
            vec!["config", "user.name", "Fixture"],
            vec!["config", "user.email", "fixture@example.invalid"],
        ] {
            git(&root, &args);
        }
        fs::write(root.join("source.txt"), "base\n").unwrap();
        fs::write(root.join("staged.txt"), "staged\n").unwrap();
        git(&root, &["add", "source.txt", "staged.txt"]);
        git(&root, &["commit", "-q", "-m", "base"]);
        fs::write(root.join("staged.txt"), "next\n").unwrap();
        git(&root, &["add", "staged.txt"]);
        fs::write(root.join("untracked.txt"), "private\n").unwrap();
        let base = git(&root, &["rev-parse", "HEAD"]);
        (dir, root, base)
    }

    fn git(root: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("LC_ALL", "C")
            .current_dir(root)
            .args(args.iter().map(OsStr::new))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
    }

    fn document(path: &str, content: &str) -> Document {
        Document {
            path: path.into(),
            sha256: digest(content),
            content: content.into(),
            executable: false,
        }
    }

    #[test]
    fn only_a_portable_path_with_a_matching_digest_is_a_document() {
        assert!(document("docs/spec.md", "Review\n").valid());
        for path in [
            "../escape.md",
            "/absolute.md",
            "docs//spec.md",
            ".hidden.md",
        ] {
            let mut bad = document("docs/spec.md", "Review\n");
            bad.path = path.into();
            assert!(!bad.valid(), "{path}");
        }
        let mut bad = document("docs/spec.md", "Review\n");
        bad.content = "Changed\n".into();
        assert!(!bad.valid());
    }

    #[tokio::test]
    async fn approved_documents_commit_alone_and_leave_every_other_entry_in_place() {
        let (_keep, stop) = tokio::sync::watch::channel(false);
        let (dir, root, base) = repo();
        let scratch = dir.path();
        let documents = [
            document("docs/spec.md", "Review the contract\n"),
            document("source.txt", "approved\n"),
        ];
        let saved_commit = commit(scratch, &root, &base, &documents, &stop)
            .await
            .unwrap();
        assert_ne!(saved_commit, base);
        assert_eq!(
            git(&root, &["show", &format!("{saved_commit}:docs/spec.md")]),
            "Review the contract"
        );
        assert_eq!(
            git(&root, &["show", &format!("{saved_commit}:source.txt")]),
            "approved"
        );
        // Only the reviewed paths entered the commit.
        assert_eq!(
            git(&root, &["ls-tree", "-r", "--name-only", &saved_commit]),
            "docs/spec.md\nsource.txt\nstaged.txt"
        );
        assert_eq!(
            git(&root, &["show", &format!("{saved_commit}:staged.txt")]),
            "staged"
        );
        // The real index still holds the user's staged entry and nothing else.
        assert_eq!(
            git(&root, &["diff", "--cached", "--name-only"]),
            "staged.txt"
        );
        assert_eq!(
            fs::read_to_string(root.join("staged.txt")).unwrap(),
            "next\n"
        );
        assert!(!root.join("docs").exists(), "commit writes objects only");
        // Repeating the same commit is a no-op rather than an empty commit.
        assert_eq!(
            commit(scratch, &root, &saved_commit, &documents, &stop)
                .await
                .unwrap(),
            saved_commit
        );
        assert_eq!(
            commit(scratch, &root, &base, &[], &stop).await.unwrap(),
            base
        );
    }

    #[tokio::test]
    async fn a_changed_or_unsafe_document_never_reaches_a_commit() {
        let (_keep, stop) = tokio::sync::watch::channel(false);
        let (dir, root, base) = repo();
        let scratch = dir.path();
        let mut forged = document("docs/spec.md", "Reviewed\n");
        forged.content = "Different\n".into();
        assert_eq!(
            commit(scratch, &root, &base, &[forged], &stop)
                .await
                .unwrap_err(),
            E::WorktreeChanged
        );
        let mut escape = document("docs/spec.md", "Reviewed\n");
        escape.path = "../escape.md".into();
        assert_eq!(
            commit(scratch, &root, &base, &[escape], &stop)
                .await
                .unwrap_err(),
            E::WorktreeChanged
        );
    }

    #[test]
    fn a_snapshot_that_no_longer_matches_the_worktree_is_rejected() {
        let (_dir, root, _base) = repo();
        let documents = [document("source.txt", "base\n")];
        current(&root, &documents).unwrap();
        fs::write(root.join("source.txt"), "edited after review\n").unwrap();
        assert_eq!(current(&root, &documents).unwrap_err(), E::WorktreeChanged);
        fs::remove_file(root.join("source.txt")).unwrap();
        assert_eq!(
            current(&root, &documents).unwrap_err(),
            E::ProjectUnavailable
        );
    }

    #[tokio::test]
    async fn materialize_writes_only_the_reviewed_paths() {
        let (_keep, stop) = tokio::sync::watch::channel(false);
        let (_dir, root, _base) = repo();
        let documents = [
            document("docs/spec.md", "Review the contract\n"),
            document("source.txt", "approved\n"),
        ];
        materialize(&root, &documents, &stop).await.unwrap();
        assert_eq!(
            fs::read_to_string(root.join("docs/spec.md")).unwrap(),
            "Review the contract\n"
        );
        assert_eq!(
            fs::read_to_string(root.join("source.txt")).unwrap(),
            "approved\n"
        );
        assert_eq!(
            fs::read_to_string(root.join("staged.txt")).unwrap(),
            "next\n"
        );
        assert_eq!(
            fs::read_to_string(root.join("untracked.txt")).unwrap(),
            "private\n"
        );
    }
}
