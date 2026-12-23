use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use reylo::sqlx::SqliteConnection;
use sakti_protocol::LocalSkill;
use serde_json::{Value, json};

use super::{Grant, bounded, skill_inventory};
use crate::{
    db::{self, Policy},
    projects::skill_access::{enabled, metadata, read_enabled, read_file},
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
    let root = root.to_owned();
    let roots = skill_inventory::roots();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        rt.block_on(async move {
            let mut db = db::connect_sqlite(&root.join("host.sqlite3"), Policy::Observation)
                .await
                .ok()?;
            catalog_async(&mut db, &root, &roots).await
        })
    })
    .join()
    .ok()
    .flatten()
}

async fn inventory(
    db: &mut SqliteConnection,
    root: &Path,
    roots: &[PathBuf],
) -> Option<Vec<(LocalSkill, PathBuf)>> {
    let enabled = read_enabled(db).await.ok()?;
    let root = root.to_owned();
    let roots = roots.to_vec();
    tokio::task::spawn_blocking(move || enabled.paths(&root, &roots))
        .await
        .ok()
}

async fn catalog_async(
    db: &mut SqliteConnection,
    root: &Path,
    roots: &[PathBuf],
) -> Option<Catalog> {
    let entries = inventory(db, root, roots).await?;
    tokio::task::spawn_blocking(move || render_catalog(entries))
        .await
        .ok()
        .flatten()
}

fn render_catalog(inventory: Vec<(LocalSkill, PathBuf)>) -> Option<Catalog> {
    const MAX_CATALOG_BYTES: usize = 4096;
    let mut names = HashSet::new();
    let mut entries = Vec::new();
    // The inventory yields managed skills first, then imported skills, each in stable order.
    for (item, directory) in inventory {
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
    let mut db = db::connect_sqlite(&grant.root.join("host.sqlite3"), Policy::Observation)
        .await
        .ok()?;
    if !grant.current_sqlx(&mut db).await.ok()? {
        return None;
    }
    let result = resolve(
        &mut db,
        &grant.root,
        &skill_inventory::roots(),
        grant.skills.get()?.as_ref()?,
        request,
    )
    .await?;
    if !grant.current_sqlx(&mut db).await.ok()? {
        return None;
    }
    (result.to_string().len() <= 32 * 1024).then_some(result)
}

enum Request {
    List(usize),
    Read(String, String),
}

async fn resolve(
    db: &mut SqliteConnection,
    root: &Path,
    roots: &[PathBuf],
    catalog: &Catalog,
    request: Request,
) -> Option<Value> {
    match request {
        Request::List(offset) => {
            let inventory = inventory(db, root, roots).await?;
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
            if !enabled(db, &entry.id, local).await? {
                return Some(json!({"error":"skill_unavailable"}));
            }
            let id = entry.id.clone();
            let managed_directory = entry.directory.clone();
            let roots = roots.to_vec();
            let (content, path) = tokio::task::spawn_blocking(move || {
                let directory = if local {
                    match skill_inventory::scan(&roots) {
                        Ok(skills) => skills
                            .into_iter()
                            .find_map(|(skill, p)| (skill.id == id).then_some(p)),
                        Err(_) => return None,
                    }
                } else {
                    Some(managed_directory)
                };
                let content = directory.and_then(|directory| {
                    if path != "SKILL.md" {
                        let manifest =
                            std::fs::symlink_metadata(directory.join("SKILL.md")).ok()?;
                        if !manifest.is_file() {
                            return None;
                        }
                    }
                    read_file(&directory, &path)
                });
                Some((content, path))
            })
            .await
            .ok()
            .flatten()?;
            if !enabled(db, &entry.id, local).await? {
                return Some(json!({"error":"skill_unavailable"}));
            }
            Some(match content {
                Some(content) => json!({"name":name,"path":path,"content":content}),
                None => json!({"error":"skill_file_unavailable"}),
            })
        }
    }
}

pub(crate) fn prompt_catalog(root: &Path) -> Option<String> {
    catalog(root).map(|catalog| format_prompt_catalog(&catalog))
}

pub(crate) async fn prompt_catalog_sqlx(db: &mut SqliteConnection, root: &Path) -> Option<String> {
    catalog_async(db, root, &skill_inventory::roots())
        .await
        .map(|catalog| format_prompt_catalog(&catalog))
}

fn format_prompt_catalog(catalog: &Catalog) -> String {
    const MAX_PROMPT_BYTES: usize = 4096;
    let mut out = String::from(
        "Available enabled skills (call skill.read({ name }) for SKILL.md, or skill.read({ name, path }) for supporting files):",
    );
    let mut shown = 0usize;
    for entry in catalog.entries.iter().take(PAGE_SIZE) {
        let desc = entry.description.trim();
        let mut chars = desc.chars();
        let mut short: String = chars.by_ref().take(180).collect();
        if chars.next().is_some() {
            short.push('…');
        }
        let line = format!("\n{}", json!({"name":entry.name,"description":short}));
        if out.len() + line.len() + 96 > MAX_PROMPT_BYTES {
            break;
        }
        out.push_str(&line);
        shown += 1;
    }
    if catalog.entries.len() > shown {
        let more = catalog.entries.len() - shown;
        out.push_str(&format!(
            "\n…and {more} more enabled skill(s); call skill.list({{ offset: {shown} }}) to browse the rest."
        ));
    }
    out
}

/// Explicit single-file skill read. Never accepts a model-selected filesystem path.
pub(crate) async fn codemode_skill(root: PathBuf, args: Value) -> Result<Value, String> {
    let fields = args.as_object().ok_or("Expected skill arguments")?;
    if !fields.contains_key("name")
        || fields.len() > 2
        || (fields.len() == 2 && !fields.contains_key("path"))
    {
        return Err("Expected skill name and optional relative path".into());
    }
    let name = bounded(&args["name"], 256)
        .ok_or("Invalid skill name")?
        .to_owned();
    let path = match args.get("path") {
        None | Some(Value::Null) => "SKILL.md".to_owned(),
        Some(value) => bounded(value, 512)
            .ok_or("Invalid skill file path")?
            .to_owned(),
    };
    let roots = skill_inventory::roots();
    let mut db = db::connect_sqlite(&root.join("host.sqlite3"), Policy::Observation)
        .await
        .map_err(|_| "Skill unavailable")?;
    let catalog = catalog_async(&mut db, &root, &roots)
        .await
        .ok_or("Skill unavailable")?;
    resolve(&mut db, &root, &roots, &catalog, Request::Read(name, path))
        .await
        .filter(|value| value.to_string().len() <= 32 * 1024)
        .ok_or_else(|| "Skill unavailable".into())
}

/// Paginated metadata listing of enabled skills for Code Mode roles.
pub(crate) async fn codemode_skill_list(root: PathBuf, args: Value) -> Result<Value, String> {
    let fields = args.as_object().ok_or("Expected object arguments")?;
    if fields.len() > 1 || (fields.len() == 1 && !fields.contains_key("offset")) {
        return Err("Expected optional offset".into());
    }
    let offset = match args.get("offset") {
        None | Some(Value::Null) => 0usize,
        Some(value) => usize::try_from(value.as_u64().ok_or("Invalid offset")?)
            .map_err(|_| "Invalid offset")?
            .min(8192),
    };
    let roots = skill_inventory::roots();
    let mut db = db::connect_sqlite(&root.join("host.sqlite3"), Policy::Observation)
        .await
        .map_err(|_| "Skill catalog unavailable")?;
    let Some(catalog) = catalog_async(&mut db, &root, &roots).await else {
        return Ok(json!({"skills": [], "next_offset": Value::Null}));
    };
    resolve(&mut db, &root, &roots, &catalog, Request::List(offset))
        .await
        .filter(|value| value.to_string().len() <= 32 * 1024)
        .ok_or_else(|| "Skill catalog unavailable".into())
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

    #[test]
    fn codemode_prompt_metadata_is_bounded_and_points_to_the_next_page() {
        let catalog = Catalog {
            entries: (0..30)
                .map(|i| Entry {
                    id: i.to_string(),
                    directory: PathBuf::new(),
                    name: format!("skill-{i}"),
                    description: "First line\nSecond line ".repeat(20),
                })
                .collect(),
            summary: String::new(),
        };
        let prompt = format_prompt_catalog(&catalog);
        assert!(prompt.len() <= 4096);
        let rows: Vec<Value> = prompt
            .lines()
            .skip(1)
            .take_while(|line| line.starts_with('{'))
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert!(!rows.is_empty() && rows.len() <= PAGE_SIZE);
        assert_eq!(rows[0]["name"], "skill-0");
        assert!(prompt.contains(&format!("skill.list({{ offset: {} }})", rows.len())));
    }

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

        let mut db = db::connect_sqlite(&root.path().join("host.sqlite3"), Policy::ServiceStartup)
            .await
            .unwrap();
        reylo::sqlx::raw_sql(include_str!(
            "../../tests/fixtures/schema/managed-skills.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        reylo::sqlx::raw_sql(
            "CREATE TABLE plan_turns(request_id TEXT, status TEXT);
             INSERT INTO plan_turns VALUES ('turn', 'running');",
        )
        .execute(&mut db)
        .await
        .unwrap();
        reylo::sqlx::query(
            "INSERT INTO managed_skills VALUES
             (?1,'owner/repo','enabled','Enabled',1), (?2,'owner/repo','disabled','Disabled',0),
             (?3,'second/repo','duplicate','Duplicate',1)",
        )
        .bind(&id)
        .bind(&disabled)
        .bind(&duplicate)
        .execute(&mut db)
        .await
        .unwrap();

        let grant = Arc::new(Grant {
            onboarding_pi: None,
            worker_channel: None,
            root: root.path().to_owned(),
            host: None,
            approval_session: Default::default(),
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
        let prompt = format_prompt_catalog(&catalog(root.path()).unwrap());
        assert!(prompt.contains(r#""name":"enabled""#));
        assert!(!prompt.contains("Disabled metadata."));
        let listed = codemode_skill_list(root.path().to_owned(), json!({}))
            .await
            .unwrap();
        assert!(listed["skills"].as_array().unwrap().iter().any(|skill| {
            skill["name"] == "enabled"
                && skill["description"] == "Use when checking an enabled skill."
        }));
        for (path, expected) in [
            ("references/notes.md", "Supporting notes"),
            ("../outside.md", ""),
        ] {
            let result = codemode_skill(
                root.path().to_owned(),
                json!({"name":"enabled","path":path}),
            )
            .await
            .unwrap();
            if expected.is_empty() {
                assert_eq!(result["error"], "skill_file_unavailable");
            } else {
                assert_eq!(result["content"], expected);
            }
        }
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
        reylo::sqlx::query("UPDATE managed_skills SET enabled=0 WHERE id=?1")
            .bind(&id)
            .execute(&mut db)
            .await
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
        let next_catalog = catalog(root.path()).unwrap();
        assert!(next_catalog.summary.contains("Duplicate metadata."));
        grant.revoke();
        assert!(session.invoke(Some((NAME, &json!({})))).await.is_none());
    }

    #[tokio::test]
    async fn imported_skill_is_read_from_the_scanned_directory() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".agents");
        let directory = root.join("skills/imported");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("SKILL.md"), "Imported skill").unwrap();
        let roots = [root];
        let (skill, _) = skill_inventory::scan(&roots).unwrap().pop().unwrap();
        let file = home.path().join("host.sqlite3");
        let mut db = db::connect_sqlite(&file, Policy::ServiceStartup)
            .await
            .unwrap();
        reylo::sqlx::raw_sql(include_str!(
            "../../tests/fixtures/schema/managed-skills.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        reylo::sqlx::query("INSERT INTO local_skill_enablement VALUES (?1)")
            .bind(&skill.id)
            .execute(&mut db)
            .await
            .unwrap();
        let catalog = catalog_async(&mut db, home.path(), &roots).await.unwrap();
        let result = resolve(
            &mut db,
            home.path(),
            &roots,
            &catalog,
            Request::Read("imported".into(), "SKILL.md".into()),
        )
        .await
        .unwrap();
        assert_eq!(result["content"], "Imported skill");

        fs::remove_file(directory.join("SKILL.md")).unwrap();
        let result = resolve(
            &mut db,
            home.path(),
            &roots,
            &catalog,
            Request::Read("imported".into(), "SKILL.md".into()),
        )
        .await
        .unwrap();
        assert_eq!(result["error"], "skill_file_unavailable");
    }
}
