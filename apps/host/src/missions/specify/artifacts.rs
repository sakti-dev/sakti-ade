//! SQLite is authoritative. Publish each readable file by same-directory rename.
//! Linux procfd anchors and O_NOFOLLOW prevent traversal through replaced components.
use super::{Fault, ResultOf, STORE, Specify, context, store};
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::SpecificationRevision;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

fn dir(p: &Path) -> ResultOf<File> {
    Ok(OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(p)?)
}
fn at(parent: &File, name: &str) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", parent.as_raw_fd())).join(name)
}
fn child(parent: &File, name: &str) -> ResultOf<File> {
    let path = at(parent, name);
    match fs::DirBuilder::new().mode(0o700).create(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    dir(&path)
}
pub(super) fn runtime_dir(root: &Path) -> ResultOf<PathBuf> {
    let d = child(&dir(root)?, "specify-runtime")?;
    let p = root.join("specify-runtime");
    // Root is private Host data; no repository-controlled cwd enters the port.
    if !d.metadata()?.is_dir() {
        return Err(STORE);
    }
    Ok(p)
}
fn publish(d: &File, name: &str, bytes: &[u8]) -> ResultOf<()> {
    let dst = at(d, name);
    match fs::symlink_metadata(&dst) {
        // Rename replaces a leaf symlink itself. Never follow it, even if its target exists.
        Ok(md) if md.file_type().is_symlink() => {}
        Ok(md) if !md.file_type().is_file() => return Err(STORE),
        Ok(md) if md.len() == bytes.len() as u64 => {
            use std::io::Read;
            let mut found = Vec::with_capacity(bytes.len());
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&dst)?
                .take(bytes.len() as u64 + 1)
                .read_to_end(&mut found)?;
            if found == bytes {
                return Ok(());
            }
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let tmp = at(d, &format!(".{}.tmp", uuid::Uuid::new_v4()));
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = (|| {
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, &dst)?;
        d.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(result?)
}
pub(super) fn mirror(root: &Path, r: &SpecificationRevision) -> ResultOf<()> {
    if context::uuid(&r.mission_id)? != r.mission_id || r.revision == 0 {
        return Err(STORE);
    }
    let mut d = dir(root)?;
    for name in [
        "missions",
        &r.mission_id,
        "specification",
        "revisions",
        &r.revision.to_string(),
    ] {
        d = child(&d, name)?;
    }
    publish(&d, "SPEC.md", r.content.markdown.as_bytes())?;
    for p in &r.content.projects {
        let id = context::uuid(&p.project_id)?;
        publish(&d, &format!("{id}.md"), p.markdown.as_bytes())?;
    }
    Ok(())
}
pub(super) async fn repair_all(root: &Path, db: &mut SqliteConnection) -> ResultOf<()> {
    // Release each read statement before touching the filesystem. No SQLite snapshot or lock
    // is held across mirror I/O, and memory is bounded even after years of edits.
    let mut cursor = 0_i64;
    let mut failed = false;
    loop {
        let next = sqlx::query_as::<_, (i64, String, u32, String, Option<String>, String)>(
            "SELECT rowid,mission_id,revision,origin,source_turn_id,content
             FROM specify_revisions WHERE rowid>? ORDER BY rowid LIMIT 1",
        )
        .bind(cursor)
        .fetch_optional(&mut *db)
        .await?;
        let Some((seq, mission, number, origin, source, content)) = next else {
            break;
        };
        let revision = store::parse_revision(mission, number, (origin, source, content))?;
        let root = root.to_owned();
        if !matches!(
            tokio::task::spawn_blocking(move || mirror(&root, &revision)).await,
            Ok(Ok(()))
        ) {
            failed = true;
        }
        cursor = seq;
    }
    if failed {
        Err(Fault::Code("store_unavailable"))
    } else {
        Ok(())
    }
}
impl Specify {
    pub(super) async fn materialize(&self, revision: SpecificationRevision) {
        let root = self.0.root.clone();
        if !matches!(
            tokio::task::spawn_blocking(move || mirror(&root, &revision)).await,
            Ok(Ok(()))
        ) {
            tracing::warn!("Specify revision saved in SQLite; mirror needs repair");
        }
    }
}
