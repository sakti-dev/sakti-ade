use super::skill_inventory;
use rusqlite::{Connection, OptionalExtension};
use sakti_protocol::LocalSkill;
use std::{
    collections::HashSet,
    ffi::CString,
    fs::File,
    io::Read,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::MetadataExt,
    },
    path::{Component, Path, PathBuf},
};

const MAX_BYTES: u64 = 12 * 1024;

pub(crate) fn enabled_skills(
    db: &Connection,
    root: &Path,
    roots: &[PathBuf],
) -> Option<Vec<(LocalSkill, PathBuf)>> {
    let mut stmt = db.prepare(
                "SELECT id, source, slug, name FROM managed_skills WHERE enabled=1 ORDER BY source, slug, id",
            ).ok()?;
    let entries = stmt
        .query_map([], |row| {
            Ok(LocalSkill {
                id: row.get(0)?,
                source: row.get(1)?,
                slug: row.get(2)?,
                name: row.get(3)?,
                enabled: true,
            })
        })
        .ok()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .ok()?;
    let mut entries: Vec<_> = entries
        .into_iter()
        .filter_map(|skill| {
            let directory = managed_path(root, &skill.id)?;
            std::fs::symlink_metadata(directory.join("SKILL.md"))
                .ok()?
                .is_file()
                .then_some((skill, directory))
        })
        .collect();
    let mut stmt = db.prepare("SELECT id FROM local_skill_enablement").ok()?;
    let enabled = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .ok()?
        .collect::<rusqlite::Result<HashSet<_>>>()
        .ok()?;
    if !enabled.is_empty() {
        entries.extend(
            skill_inventory::scan(roots)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(mut skill, directory)| {
                    skill.enabled = enabled.contains(&skill.id);
                    skill.enabled.then_some((skill, directory))
                }),
        );
    }
    Some(entries)
}

fn managed_path(root: &Path, id: &str) -> Option<PathBuf> {
    let parsed = uuid::Uuid::parse_str(id).ok()?;
    (parsed.to_string() == id).then(|| root.join("skills").join(id))
}

pub(crate) fn enabled(db: &Connection, id: &str, local: bool) -> Option<bool> {
    let sql = if local {
        "SELECT 1 FROM local_skill_enablement WHERE id=?1"
    } else {
        "SELECT enabled FROM managed_skills WHERE id=?1"
    };
    db.query_row(sql, [id], |row| row.get::<_, bool>(0))
        .optional()
        .ok()
        .map(|value| value.unwrap_or(false))
}

pub(crate) fn read_file(directory: &Path, path: &str) -> Option<String> {
    if path
        .split('/')
        .any(|part| part.is_empty() || part.starts_with('.'))
        || !Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return None;
    }
    let root = File::open("/").ok()?;
    let relative_dir = directory.strip_prefix("/").ok()?;
    let directory = pin(&root, relative_dir, libc::O_DIRECTORY, false)?;
    let file = pin(&directory, Path::new(path), 0, true)?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.nlink() != 1 || metadata.len() > MAX_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(format!("/proc/self/fd/{}", file.as_raw_fd()))
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_BYTES || bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn pin(directory: &File, path: &Path, flags: i32, same_mount: bool) -> Option<File> {
    #[repr(C)]
    struct OpenHow {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    let path = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    let how = OpenHow {
        flags: (libc::O_PATH | libc::O_CLOEXEC | flags) as u64,
        mode: 0,
        // RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS | optional RESOLVE_NO_XDEV
        resolve: 0x08 | 0x04 | 0x02 | u64::from(same_mount),
    };
    // SAFETY: live directory FD, C string and immutable open_how v0.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            directory.as_raw_fd(),
            path.as_ptr(),
            &raw const how,
            size_of::<OpenHow>(),
        )
    };
    if fd < 0 {
        return None;
    }
    // SAFETY: the kernel returned a fresh owned descriptor.
    Some(unsafe { File::from_raw_fd(fd as i32) })
}

pub(crate) fn metadata(item: &LocalSkill, directory: &Path) -> (String, String) {
    #[derive(serde::Deserialize)]
    struct Frontmatter {
        name: String,
        description: String,
    }

    let manifest = read_file(directory, "SKILL.md");
    let frontmatter = manifest
        .as_deref()
        .and_then(skill::skills::extract_frontmatter)
        .and_then(|(yaml, _)| serde_yml::from_str::<Frontmatter>(yaml).ok());
    let (name, description) = match frontmatter {
        Some(meta) if !meta.name.trim().is_empty() && meta.name.chars().count() <= 64 => (
            meta.name,
            meta.description
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        ),
        _ => (item.slug.clone(), String::new()),
    };
    let description: String = description.chars().take(1024).collect();
    (name, description)
}
