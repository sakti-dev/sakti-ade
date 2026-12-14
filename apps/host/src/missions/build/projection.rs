//! Linux descriptor-relative filesystem operations: never traverse a symlink component.
use super::{
    Builds, DB,
    git::{self, G, Stop},
};
use sakti_protocol::{
    BuildPreparation, BuildPreparationError as E, BuildWorktree, SpecificationRevision,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
};
const MAX: usize = 256 * 1024;
pub(crate) const REVIEW_REPORT: &str = "verify.md";
fn fail(_: io::Error) -> E {
    E::ProjectionFailed
}
pub(crate) struct Dir(File);
impl Dir {
    fn open(p: &Path) -> io::Result<Self> {
        Ok(Self(
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(p)?,
        ))
    }
    fn at(&self, n: &str) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.0.as_raw_fd())).join(n)
    }
    pub(crate) fn walk(p: &Path, create: bool) -> G<Self> {
        if !p.is_absolute() {
            return Err(E::PathTaken);
        }
        let mut d = Self::open(Path::new("/")).map_err(fail)?;
        for part in p.components() {
            match part {
                Component::RootDir => (),
                Component::Normal(n) => {
                    let name = n.to_str().ok_or(E::PathTaken)?;
                    let path = d.at(name);
                    if create {
                        match fs::create_dir(&path) {
                            Ok(()) => d.0.sync_all().map_err(fail)?,
                            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                            Err(e) => return Err(fail(e)),
                        }
                    }
                    d = Self::open(&path).map_err(|_| E::PathTaken)?;
                }
                _ => return Err(E::PathTaken),
            }
        }
        Ok(d)
    }
    pub(crate) fn reserve(&self, leaf: &str) -> G<Self> {
        let p = self.at(leaf);
        fs::create_dir(&p).map_err(|_| E::PathTaken)?;
        self.0.sync_all().map_err(fail)?;
        Self::open(&p).map_err(fail)
    }
    pub(crate) fn identity(&self) -> G<String> {
        let m = self.0.metadata().map_err(fail)?;
        Ok(format!("{}:{}", m.dev(), m.ino()))
    }
    fn contents(&self) -> G<Vec<String>> {
        fs::read_dir(self.at("."))
            .map_err(fail)?
            .take(5)
            .map(|r| {
                r.map_err(fail)?
                    .file_name()
                    .into_string()
                    .map_err(|_| E::WorktreeChanged)
            })
            .collect()
    }
    pub(crate) fn read(&self, n: &str) -> G<Option<Vec<u8>>> {
        let f = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.at(n))
        {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(E::WorktreeChanged),
        };
        let m = f.metadata().map_err(fail)?;
        if !m.is_file() || m.nlink() != 1 || m.len() > MAX as u64 {
            return Err(E::WorktreeChanged);
        }
        let mut v = Vec::new();
        f.take(MAX as u64 + 1).read_to_end(&mut v).map_err(fail)?;
        if v.len() > MAX {
            return Err(E::WorktreeChanged);
        }
        Ok(Some(v))
    }
    fn publish(&self, n: &str, bytes: &[u8]) -> G<()> {
        if let Some(old) = self.read(n)? {
            return if old == bytes {
                Ok(())
            } else {
                Err(E::WorktreeChanged)
            };
        }
        self.publish_file(n, bytes, false)
    }

    pub(crate) fn publish_file(&self, n: &str, bytes: &[u8], replace: bool) -> G<()> {
        // Install a new file without replacement. Refresh an existing report by rename.
        let tmp = self.at(&format!(".sakti-{}", uuid::Uuid::new_v4()));
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(fail)?;
        let result = (|| {
            f.write_all(bytes)?;
            f.sync_all()?;
            if replace {
                fs::rename(&tmp, self.at(n))
            } else {
                fs::hard_link(&tmp, self.at(n))
            }
        })();
        let cleanup = if replace && result.is_ok() {
            Ok(())
        } else {
            fs::remove_file(&tmp)
        };
        result.map_err(fail)?;
        cleanup.map_err(fail)?;
        self.0.sync_all().map_err(fail)
    }
}
fn exclude(info: &Dir, pattern: &str) -> G<()> {
    let mut f = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(info.at("exclude"))
        .map_err(fail)?;
    let m = f.metadata().map_err(fail)?;
    if !m.is_file() || m.nlink() != 1 || m.len() > MAX as u64 {
        return Err(E::ProjectionFailed);
    }
    // SAFETY: fd is live for this scope; no blocking wait on another writer.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(E::ProjectionFailed);
    }
    let mut bytes = Vec::new();
    (&f).take(MAX as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(fail)?;
    if bytes.len() > MAX {
        return Err(E::ProjectionFailed);
    }
    if !bytes
        .split(|&b| b == b'\n')
        .any(|v| v == pattern.as_bytes())
    {
        let suffix = format!(
            "{}{pattern}\n",
            if bytes.is_empty() || bytes.ends_with(b"\n") {
                ""
            } else {
                "\n"
            }
        );
        if bytes.len() + suffix.len() > MAX {
            return Err(E::ProjectionFailed);
        }
        f.write_all(suffix.as_bytes()).map_err(fail)?;
        f.sync_all().map_err(fail)?;
        info.0.sync_all().map_err(fail)?;
    }
    Ok(())
}
pub(super) async fn apply(
    s: &Builds,
    b: &BuildPreparation,
    p: &BuildWorktree,
    tree: &Path,
    common: &Path,
    spec: &SpecificationRevision,
    stop: &Stop,
) -> G<()> {
    let rel = format!(".agents/missions/{}", b.mission_id);
    if !git::run(tree, &["ls-files", "-z", "--", &rel], stop)
        .await?
        .is_empty()
    {
        return Err(E::WorktreeChanged);
    }
    let path = PathBuf::from(
        git::text(
            tree,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "info/exclude",
            ],
            stop,
        )
        .await?,
    );
    if path != common.join("info/exclude") {
        return Err(E::ProjectionFailed);
    }
    let info = Dir::walk(&common.join("info"), true)?;
    let output = tree.join(&rel);
    let parent = Dir::walk(&tree.join(".agents/missions"), true)?;
    let bid = b.build_id.clone();
    let pid = p.project_id.clone();
    let saved: Option<String> = s
        .db({
            let b = bid.clone();
            let p = pid.clone();
            move |c| {
                Ok(c.query_row(
                    "SELECT projection_id FROM build_members WHERE build_id=? AND project_id=?",
                    rusqlite::params![b, p],
                    |r| r.get(0),
                )?)
            }
        })
        .await
        .map_err(|_| E::ProjectionFailed)?;
    let dir = match Dir::open(&parent.at(&b.mission_id)) {
        Ok(dir) => {
            if saved != Some(dir.identity()?) {
                return Err(E::WorktreeChanged);
            }
            dir
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let dir = parent.reserve(&b.mission_id)?;
            let stamp = dir.identity()?;
            s.db(move |c| {
                if c.execute(
                    "UPDATE build_members SET projection_id=? WHERE build_id=? AND project_id=?",
                    rusqlite::params![stamp, bid, pid],
                )? != 1
                {
                    return Err(DB);
                }
                Ok(())
            })
            .await
            .map_err(|_| E::ProjectionFailed)?;
            dir
        }
        Err(_) => return Err(E::WorktreeChanged),
    };
    let names = ["SPEC.md", "PROJECT.md", "manifest.json"];
    if dir
        .contents()?
        .iter()
        .any(|s| s != REVIEW_REPORT && !names.contains(&s.as_str()))
    {
        return Err(E::WorktreeChanged);
    }
    let appendix = spec
        .content
        .projects
        .iter()
        .find(|a| a.project_id == p.project_id)
        .map_or("No repository-specific appendix.\n", |a| {
            a.markdown.as_str()
        });
    let manifest = serde_json::to_vec_pretty(&serde_json::json!({ "mission_id": b.mission_id, "project_id": p.project_id, "build_id": b.build_id, "specification_revision": b.specification_revision, "base_branch": p.base_branch, "base_commit": p.base_commit })).map_err(|_|E::ProjectionFailed)?;
    let files = [
        spec.content.markdown.as_bytes(),
        appendix.as_bytes(),
        manifest.as_slice(),
    ];
    // Check all existing content before repairing any missing peer file.
    for (name, expected) in names.iter().zip(files) {
        if dir.read(name)?.is_some_and(|old| old != expected) {
            return Err(E::WorktreeChanged);
        }
    }
    exclude(&info, &format!("/{rel}/"))?;
    for (name, expected) in names.iter().zip(files) {
        dir.publish(name, expected)?;
    }
    if git::stamp(&output)? != dir.identity()? {
        return Err(E::WorktreeChanged);
    }
    Ok(())
}
