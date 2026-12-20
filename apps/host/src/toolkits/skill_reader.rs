use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use rusqlite::Connection;
use serde_json::{Value, json};

use super::{Grant, bounded, skill_inventory};
use crate::{
    db::{self, Policy},
    projects::skill_access::{enabled, enabled_skills, metadata, read_file},
};

pub(super) const NAME: &str = "read_skill";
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

/// Explicit single-file skill read. Never accepts a model-selected filesystem path.
pub(crate) async fn codemode_skill(root: PathBuf, args: Value) -> Result<Value, String> {
    if !super::exact(&args, &["name"]) {
        return Err("Expected skill name".into());
    }
    let name = bounded(&args["name"], 256)
        .ok_or("Invalid skill name")?
        .to_owned();
    tokio::task::spawn_blocking(move || {
        let roots = skill_inventory::roots();
        let db = db::open(root.join("host.sqlite3"), Policy::Observation).ok()?;
        let catalog = catalog_from(&db, &root, &roots)?;
        let value = resolve(
            &db,
            &root,
            &roots,
            &catalog,
            Request::Read(name, "SKILL.md".into()),
        )?;
        (value.to_string().len() <= 32768).then_some(value)
    })
    .await
    .map_err(|_| "Skill unavailable")?
    .ok_or_else(|| "Skill unavailable".into())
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
            worker_channel: None,
            root: root.path().to_owned(),
            host: None,
            stop: OnceLock::new(),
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
            notifications: OnceLock::new(),
            index: OnceLock::new(),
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
