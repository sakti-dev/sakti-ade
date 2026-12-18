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
    sync::Arc,
};

use rusqlite::{Connection, OptionalExtension};
use sakti_protocol::LocalSkill;
use serde_json::{Value, json};

use super::{Grant, bounded, skill_inventory};
use crate::db::{self, Policy};

pub(super) const NAME: &str = "read_skill";
const MAX_BYTES: u64 = 12 * 1024;
const PAGE_SIZE: usize = 24;

pub(super) struct Catalog {
    entries: Vec<Entry>,
    pub(super) summary: String,
}

struct Entry {
    id: String,
    directory: PathBuf,
    name: String,
    description: String,
}

impl Entry {
    fn metadata(&self) -> Value {
        json!({"name":self.name,"description":self.description})
    }
}

pub(super) fn catalog(root: &Path) -> Option<Catalog> {
    let db = db::open(root.join("host.sqlite3"), Policy::Observation).ok()?;
    catalog_from(&db, root, &skill_inventory::roots())
}

fn catalog_from(db: &Connection, root: &Path, roots: &[PathBuf]) -> Option<Catalog> {
    const MAX_CATALOG_BYTES: usize = 4096;
    let mut names = HashSet::new();
    let mut entries = Vec::new();
    // The inventory yields managed skills first, then imported skills, each in stable order.
    for (item, directory) in enabled_skills(db, root, roots)? {
        let (name, description) = metadata(&item, &directory);
        if names.insert(name.clone()) {
            entries.push(Entry {
                id: item.id,
                directory,
                name,
                description,
            });
        }
    }
    if entries.is_empty() {
        return None;
    }

    let mut summary = String::from("Enabled skill metadata (JSON lines, for selection only):");
    for entry in entries.iter().take(PAGE_SIZE) {
        let line = entry.metadata().to_string();
        if summary.len() + line.len() + 1 > MAX_CATALOG_BYTES {
            break;
        }
        summary.push('\n');
        summary.push_str(&line);
    }
    Some(Catalog { entries, summary })
}

fn metadata(item: &LocalSkill, directory: &Path) -> (String, String) {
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

pub(super) async fn invoke(grant: Arc<Grant>, args: &Value) -> Option<Value> {
    let fields = args.as_object()?;
    let request = match fields.len() {
        0 => Request::List(0),
        1 if fields.contains_key("offset") => {
            Request::List(usize::try_from(args["offset"].as_u64()?).ok()?.min(8192))
        }
        1 | 2 if fields.contains_key("name") => {
            let name = bounded(&args["name"], 256)?;
            let path = if fields.len() == 1 {
                "SKILL.md"
            } else {
                bounded(&args["path"], 512)?
            };
            Request::Read(name.to_owned(), path.to_owned())
        }
        _ => return None,
    };
    let roots = skill_inventory::roots();
    tokio::task::spawn_blocking(move || {
        let db = db::open(grant.root.join("host.sqlite3"), Policy::Observation).ok()?;
        if !grant.current(&db).ok()? {
            return None;
        }
        let catalog = grant.skills.get()?.as_ref()?;
        let result = resolve(&db, &grant.root, &roots, catalog, request)?;
        if !grant.current(&db).ok()? {
            return None;
        }
        (result.to_string().len() <= 32 * 1024).then_some(result)
    })
    .await
    .ok()
    .flatten()
}

enum Request {
    List(usize),
    Read(String, String),
}

fn resolve(
    db: &Connection,
    root: &Path,
    roots: &[PathBuf],
    catalog: &Catalog,
    request: Request,
) -> Option<Value> {
    match request {
        Request::List(offset) => {
            let inventory = enabled_skills(db, root, roots)?;
            let enabled: HashSet<_> = inventory
                .iter()
                .map(|(skill, _)| skill.id.as_str())
                .collect();
            let entries = catalog
                .entries
                .iter()
                .filter(|entry| enabled.contains(entry.id.as_str()));
            let total = entries.clone().count();
            let mut bytes = 0;
            let mut skills = Vec::new();
            for entry in entries.skip(offset).take(PAGE_SIZE) {
                let value = entry.metadata();
                bytes += value.to_string().len() + 1;
                if bytes > 24 * 1024 {
                    break;
                }
                skills.push(value);
            }
            let next = offset + skills.len();
            Some(json!({"skills":skills,"next_offset":(next < total).then_some(next)}))
        }
        Request::Read(name, path) => {
            let Some(entry) = catalog.entries.iter().find(|entry| entry.name == name) else {
                return Some(json!({"error":"skill_unavailable"}));
            };
            let local = entry.id.len() == 64;
            if !enabled(db, &entry.id, local)? {
                return Some(json!({"error":"skill_unavailable"}));
            }
            let directory = if local {
                skill_inventory::scan(roots)
                    .ok()?
                    .into_iter()
                    .find_map(|(skill, path)| (skill.id == entry.id).then_some(path))
            } else {
                Some(entry.directory.clone())
            };
            let content = directory.and_then(|directory| {
                if path != "SKILL.md" {
                    let manifest = std::fs::symlink_metadata(directory.join("SKILL.md")).ok()?;
                    if !manifest.is_file() {
                        return None;
                    }
                }
                read_file(&directory, &path)
            });
            if !enabled(db, &entry.id, local)? {
                return Some(json!({"error":"skill_unavailable"}));
            }
            Some(match content {
                Some(content) => json!({"name":name,"path":path,"content":content}),
                None => json!({"error":"skill_file_unavailable"}),
            })
        }
    }
}

fn enabled_skills(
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

fn enabled(db: &Connection, id: &str, local: bool) -> Option<bool> {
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

fn read_file(directory: &Path, path: &str) -> Option<String> {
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

#[cfg(test)]
mod tests {
    use super::super::{Role, Session};
    use super::*;
    use sakti_protocol::{AgentConfiguration, AgentSelection};
    use std::{
        fs,
        os::unix::fs::symlink,
        sync::{OnceLock, atomic::AtomicBool},
    };

    #[tokio::test]
    async fn grants_list_only_enabled_skills_and_recheck_every_read() {
        let root = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let disabled = uuid::Uuid::new_v4().to_string();
        let duplicate = uuid::Uuid::new_v4().to_string();
        let directory = root.path().join("skills").join(&id);
        fs::create_dir_all(directory.join("references")).unwrap();
        let instructions = "---\nname: enabled\ndescription: Use when checking an enabled skill.\n---\nEnabled skill";
        fs::write(directory.join("SKILL.md"), instructions).unwrap();
        fs::write(directory.join("references/notes.md"), "Supporting notes").unwrap();
        let sibling = root.path().join("skills").join(&disabled);
        fs::create_dir_all(&sibling).unwrap();
        fs::write(
            sibling.join("SKILL.md"),
            "---\nname: disabled\ndescription: Disabled metadata.\n---\nDisabled skill",
        )
        .unwrap();
        symlink(sibling.join("SKILL.md"), directory.join("link.md")).unwrap();
        let duplicate_directory = root.path().join("skills").join(&duplicate);
        fs::create_dir_all(&duplicate_directory).unwrap();
        fs::write(
            duplicate_directory.join("SKILL.md"),
            "---\nname: enabled\ndescription: Duplicate metadata.\n---\nDuplicate skill",
        )
        .unwrap();

        let db = Connection::open(root.path().join("host.sqlite3")).unwrap();
        db.execute_batch(include_str!(
            "../../sql/migrations/startup-managed-skills.sql"
        ))
        .unwrap();
        db.execute_batch(
            "CREATE TABLE plan_turns(request_id TEXT, status TEXT);
             INSERT INTO plan_turns VALUES ('turn', 'running');",
        )
        .unwrap();
        db.execute(
            "INSERT INTO managed_skills VALUES
             (?1,'owner/repo','enabled','Enabled',1), (?2,'owner/repo','disabled','Disabled',0),
             (?3,'second/repo','duplicate','Duplicate',1)",
            [&id, &disabled, &duplicate],
        )
        .unwrap();

        let grant = Arc::new(Grant {
            root: root.path().to_owned(),
            operation: "turn".into(),
            selection: AgentSelection {
                profile_id: None,
                configuration: AgentConfiguration {
                    agent_id: "pi".into(),
                    model: None,
                    options: Default::default(),
                },
            },
            role: Role::Plan {
                native: None,
                projects: Vec::new(),
                exploration: None,
                validate: |_| false,
                explore: |_, _, _, _, _| unreachable!(),
                result: Default::default(),
            },
            started_ms: 0,
            claimed: AtomicBool::new(true),
            revoked: AtomicBool::new(false),
            skills: OnceLock::new(),
        });
        let mut session = Session::new(&grant, "session");
        let hint = grant.command_skill_hint().unwrap();
        assert!(hint.contains("Use when checking an enabled skill."));
        assert!(hint.contains(r#""name":"enabled""#));
        assert!(!hint.contains(&id));
        assert!(!hint.contains("Disabled metadata."));
        assert!(!hint.contains("Duplicate metadata."));
        let tools = session.invoke(None).await.unwrap();
        assert!(
            tools["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == NAME)
        );
        let listed = session.invoke(Some((NAME, &json!({})))).await.unwrap();
        assert_eq!(listed["skills"].as_array().unwrap().len(), 1);
        assert_eq!(
            listed["skills"][0],
            json!({"name":"enabled","description":"Use when checking an enabled skill."})
        );
        assert!(
            session
                .invoke(Some((NAME, &json!({"skill_id":id}))))
                .await
                .is_none()
        );
        for (path, expected) in [
            ("SKILL.md", instructions),
            ("references/notes.md", "Supporting notes"),
        ] {
            let result = session
                .invoke(Some((NAME, &json!({"name":"enabled","path":path}))))
                .await
                .unwrap();
            assert_eq!(result["content"], expected);
            assert_eq!(result["name"], "enabled");
        }
        for path in ["link.md", "../outside.md", "/outside.md"] {
            let result = session
                .invoke(Some((NAME, &json!({"name":"enabled","path":path}))))
                .await
                .unwrap();
            assert_eq!(result["error"], "skill_file_unavailable");
        }
        let result = session
            .invoke(Some((NAME, &json!({"name":"disabled"}))))
            .await
            .unwrap();
        assert_eq!(result["error"], "skill_unavailable");
        db.execute("UPDATE managed_skills SET enabled=0 WHERE id=?1", [&id])
            .unwrap();
        let result = session
            .invoke(Some((NAME, &json!({"name":"enabled"}))))
            .await
            .unwrap();
        assert_eq!(result["error"], "skill_unavailable");
        assert_eq!(
            session.invoke(Some((NAME, &json!({})))).await.unwrap()["skills"],
            json!([])
        );
        let next_catalog = catalog_from(&db, root.path(), &[]).unwrap();
        assert!(next_catalog.summary.contains("Duplicate metadata."));
        grant.revoke();
        assert!(session.invoke(Some((NAME, &json!({})))).await.is_none());
    }

    #[test]
    fn imported_skill_is_read_from_the_scanned_directory() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".agents");
        let directory = root.join("skills/imported");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("SKILL.md"), "Imported skill").unwrap();
        let roots = [root];
        let (skill, _) = skill_inventory::scan(&roots).unwrap().pop().unwrap();
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!(
            "../../sql/migrations/startup-managed-skills.sql"
        ))
        .unwrap();
        db.execute(
            "INSERT INTO local_skill_enablement VALUES (?1)",
            [&skill.id],
        )
        .unwrap();
        let catalog = catalog_from(&db, home.path(), &roots).unwrap();
        let result = resolve(
            &db,
            home.path(),
            &roots,
            &catalog,
            Request::Read("imported".into(), "SKILL.md".into()),
        )
        .unwrap();
        assert_eq!(result["content"], "Imported skill");

        fs::remove_file(directory.join("SKILL.md")).unwrap();
        let result = resolve(
            &db,
            home.path(),
            &roots,
            &catalog,
            Request::Read("imported".into(), "SKILL.md".into()),
        )
        .unwrap();
        assert_eq!(result["error"], "skill_file_unavailable");
    }
}
