//! Project workflow choices and bounded delivery of required skill instructions.
use sakti_runtime_contract::prompts::tools as tool_prompts;
use std::{
    collections::HashSet,
    fmt::Write,
    path::{Path, PathBuf},
};

use reylo::sqlx::SqliteConnection;
use sakti_protocol::LocalSkill;
use serde::{Deserialize, Serialize};

use super::{
    skill_access::{self, queries},
    skill_inventory,
};
use crate::db::{Policy, connect_sqlite};

const STORE_ERROR: &str = "Could not check required Project skills.";

#[derive(Clone, Copy, Debug)]
pub(crate) enum Role {
    Captain,
    Specify,
    Build,
    Verify,
}

const ROLES: [Role; 4] = [Role::Captain, Role::Specify, Role::Build, Role::Verify];

impl Role {
    fn label(self) -> &'static str {
        match self {
            Self::Captain => "Captain",
            Self::Specify => "Specify",
            Self::Build => "Build",
            Self::Verify => "Verify",
        }
    }

    fn candidates(self) -> &'static [&'static str] {
        match self {
            Self::Captain => &["grill-with-docs", "grilling", "domain-modeling", "research"],
            Self::Specify => &[
                "openspec",
                "speckit",
                "codebase-design",
                "grill-with-docs",
                "grilling",
                "domain-modeling",
            ],
            Self::Build => &[
                "tdd",
                "test-driven-development",
                "diagnosing-bugs",
                "codebase-design",
            ],
            Self::Verify => &[
                "code-review",
                "rust-review",
                "verification-before-completion",
            ],
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Selection {
    id: String,
    name: String,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Workflow([Vec<Selection>; 4]);

impl Workflow {
    pub(crate) fn notes(&self) -> String {
        let mut text = String::new();
        for (role, skills) in ROLES.into_iter().zip(&self.0) {
            if !skills.is_empty() {
                let names = skills
                    .iter()
                    .map(|skill| skill.name.as_str())
                    .collect::<Vec<_>>();
                let _ = writeln!(text, "- {}: {}", role.label(), names.join(", "));
            }
        }
        text
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct Round {
    options: Vec<Selection>,
}

async fn enabled_async(db: &mut SqliteConnection, root: &Path) -> Option<Vec<(Selection, String)>> {
    let enabled = skill_access::read_enabled(db).await.ok()?;
    let root = root.to_owned();
    tokio::task::spawn_blocking(move || {
        let skills = enabled.paths(&root, &skill_inventory::roots());
        let mut seen = HashSet::new();
        skills
            .into_iter()
            .filter_map(|(item, path)| {
                let (name, description) = skill_access::metadata(&item, &path);
                (!name.is_empty() && seen.insert(name.clone()))
                    .then_some((Selection { id: item.id, name }, description))
            })
            .collect()
    })
    .await
    .ok()
}

fn plain_name(name: &str) -> bool {
    name.bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

pub(crate) async fn round(db: &mut SqliteConnection, root: &Path) -> Option<(Round, String)> {
    let mut skills = enabled_async(db, root).await?;
    // The recommendation text uses plain names. Validation uses the complete catalog.
    skills.retain(|(skill, _)| plain_name(&skill.name));
    if skills.is_empty() {
        return None;
    }

    let mut options: Vec<_> = ROLES
        .into_iter()
        .flat_map(Role::candidates)
        .filter_map(|name| skills.iter().find(|(skill, _)| skill.name == *name))
        .collect();
    options.extend(skills.iter());
    let mut shown = HashSet::new();
    options.retain(|(skill, _)| shown.insert(skill.name.as_str()));
    options.truncate(24);

    let mut text = String::new();
    for (index, phase) in ROLES.into_iter().enumerate() {
        let mut relevant = phase.candidates().iter().filter_map(|name| {
            options
                .iter()
                .copied()
                .find(|(skill, _)| skill.name == *name)
        });
        let first = relevant.next();
        if index > 0 {
            text.push_str("\n---\n\n");
        }
        let question = match first {
            Some((skill, _)) => format!(
                "Should {} always load `{}` for this Project?",
                phase.label(),
                skill.name
            ),
            None => format!(
                "Should {} start without any required skills for this Project?",
                phase.label()
            ),
        };
        let recommendation =
            first.map_or("None".to_owned(), |(skill, _)| format!("`{}`", skill.name));
        let _ = writeln!(
            text,
            "❓ **Q{}** - **{}** — {question}\n\n➡️ **Recommended:** {recommendation}.",
            index + 1,
            phase.label()
        );
        if let Some((_, description)) = first {
            let _ = writeln!(
                text,
                "{}",
                description.chars().take(150).collect::<String>()
            );
        }
        let alternatives = relevant
            .map(|(skill, _)| format!("`{}`", skill.name))
            .collect::<Vec<_>>();
        if !alternatives.is_empty() {
            let _ = writeln!(text, "\nOther options: {}.", alternatives.join(", "));
        }
    }
    text.push_str("\n**Other enabled skills you can choose**\n\n");
    for (skill, description) in &options {
        let _ = writeln!(
            text,
            "- `{}` — {}",
            skill.name,
            description.chars().take(150).collect::<String>()
        );
    }
    text.push_str("\nReply with one answer per role, for example `Q1 yes, Q2 none, Q3 yes, Q4 none`. Use names separated by spaces to choose multiple skills. Reply `skip` to leave all four roles without required skills.");
    Some((
        Round {
            options: options
                .into_iter()
                .map(|(skill, _)| skill.clone())
                .collect(),
        },
        text,
    ))
}

pub(crate) async fn select(
    db: &mut SqliteConnection,
    root: &Path,
    names: &[Vec<String>; 4],
) -> Result<Workflow, String> {
    if names.iter().all(Vec::is_empty) {
        return Ok(Workflow(Default::default()));
    }
    let catalog = enabled_async(db, root)
        .await
        .ok_or("Could not read the enabled skill catalog.")?;
    let mut selected: [Vec<Selection>; 4] = Default::default();
    let mut invalid = Vec::new();
    for ((role, selection), names) in ROLES.into_iter().zip(&mut selected).zip(names) {
        if names.len() > 4 {
            invalid.push(format!(
                "{} allows up to four required skills.",
                role.label()
            ));
            continue;
        }
        let mut seen = HashSet::new();
        for name in names {
            if seen.insert(name) {
                if let Some((skill, _)) = catalog.iter().find(|(skill, _)| skill.name == *name) {
                    selection.push(skill.clone());
                } else if !name.is_empty() && name.len() <= 128 && plain_name(name) {
                    invalid.push(format!("`{name}` is unavailable for {}.", role.label()));
                } else {
                    invalid.push(format!(
                        "A skill name is invalid or unavailable for {}.",
                        role.label()
                    ));
                }
            }
        }
    }
    if invalid.is_empty() {
        Ok(Workflow(selected))
    } else {
        Err(format!(
            "{} Use exact names from the enabled catalog in skill.list. If an agreed skill is unavailable, ask the user how to proceed.",
            invalid.join(" ")
        ))
    }
}

pub(crate) async fn instructions_async(
    db: &mut SqliteConnection,
    root: &Path,
    projects: &[String],
    role: Role,
) -> Result<String, String> {
    if projects.is_empty()
        || !queries::has_project_onboarding::Query
            .run(&mut *db)
            .await
            .map_err(|_| STORE_ERROR)?
            .present
    {
        return Ok(String::new());
    }
    let mut selected = Vec::new();
    for project in projects {
        let row = queries::project_workflow_skills::Query {
            project_id: project,
        }
        .run(&mut *db)
        .await
        .map_err(|_| STORE_ERROR)?;
        if let Some(raw) = row.and_then(|row| row.workflow) {
            select_for_project(&mut selected, project, role, &raw)?;
        }
    }
    if selected.is_empty() {
        return Ok(String::new());
    }
    let enabled = skill_access::read_enabled(db)
        .await
        .map_err(|_| STORE_ERROR)?;
    let root = root.to_owned();
    tokio::task::spawn_blocking(move || {
        let inventory = enabled.paths(&root, &skill_inventory::roots());
        render_instructions(selected, &inventory, role)
    })
    .await
    .map_err(|_| STORE_ERROR)?
}

struct RequiredSkill {
    selection: Selection,
    scope: Vec<String>,
}

fn select_for_project(
    selected: &mut Vec<RequiredSkill>,
    project: &str,
    role: Role,
    raw: &str,
) -> Result<(), String> {
    let workflow: Workflow = serde_json::from_str(raw).map_err(|_| STORE_ERROR)?;
    for selection in workflow
        .0
        .into_iter()
        .nth(role as usize)
        .into_iter()
        .flatten()
    {
        if let Some(saved) = selected
            .iter_mut()
            .find(|saved| saved.selection.id == selection.id)
        {
            saved.scope.push(project.to_owned());
        } else {
            selected.push(RequiredSkill {
                selection,
                scope: vec![project.to_owned()],
            });
        }
    }
    Ok(())
}

fn render_instructions(
    selected: Vec<RequiredSkill>,
    inventory: &[(LocalSkill, PathBuf)],
    role: Role,
) -> Result<String, String> {
    let mut output = String::new();
    let mut missing = Vec::new();
    output.push_str(tool_prompts::SKILLS_REQUIRED);
    for RequiredSkill { selection, scope } in selected {
        let content = inventory
            .iter()
            .find(|(skill, _)| skill.id == selection.id)
            .and_then(|(_, directory)| skill_access::read_file(directory, "SKILL.md"));
        if let Some(content) = content {
            let _ = writeln!(
                output,
                "{}",
                serde_json::json!({"name":selection.name,"project_ids":scope,"instructions":content})
            );
        } else {
            missing.push(selection.name);
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "Required {} skills unavailable: {}. Enable or restore them in Settings → Skills before retrying.",
            role.label(),
            missing.join(", ")
        ));
    }
    if output.len() > 48 * 1024 {
        return Err(format!(
            "The required {} skills exceed the turn's skill budget.",
            role.label()
        ));
    }
    Ok(output)
}

pub(crate) async fn load(root: &Path, projects: Vec<String>, role: Role) -> Result<String, String> {
    if projects.is_empty() {
        return Ok(String::new());
    }
    let mut db = connect_sqlite(&root.join("host.sqlite3"), Policy::Observation)
        .await
        .map_err(|_| STORE_ERROR)?;
    instructions_async(&mut db, root, &projects, role).await
}

#[cfg(test)]
mod tests {
    use super::{Role, instructions_async, load, round, select};
    use crate::db::{Policy, connect_sqlite};
    use reylo::sqlx;
    use std::fs;

    #[tokio::test]
    async fn required_skills_use_approved_role_and_project_and_fail_closed() {
        let root = tempfile::tempdir().unwrap();
        let mut db = connect_sqlite(&root.path().join("host.sqlite3"), Policy::ProjectLookup)
            .await
            .unwrap();
        sqlx::raw_sql(include_str!(
            "../../tests/fixtures/schema/managed-skills.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        let project = ["project".to_owned()];
        assert!(
            load(root.path(), project.to_vec(), Role::Build)
                .await
                .unwrap()
                .is_empty()
        );
        sqlx::raw_sql(
            "CREATE TABLE project_onboarding (project_id TEXT PRIMARY KEY, document TEXT NOT NULL);",
        )
        .execute(&mut db)
        .await
        .unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let directory = root.path().join("skills").join(&id);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("SKILL.md"),
            "---\nname: tdd\ndescription: Test first.\n---\nWrite a failing test.",
        )
        .unwrap();
        sqlx::query("INSERT INTO managed_skills VALUES (?1,'example/source','tdd','TDD',1)")
            .bind(&id)
            .execute(&mut db)
            .await
            .unwrap();
        let (_, question) = round(&mut db, root.path()).await.unwrap();
        assert!(question.contains("**Recommended:** `tdd`"));
        assert!(
            select(
                &mut db,
                root.path(),
                &[vec![], vec![], vec!["invented".into()], vec![]]
            )
            .await
            .is_err()
        );
        let workflow = select(
            &mut db,
            root.path(),
            &[vec![], vec![], vec!["tdd".into()], vec![]],
        )
        .await
        .unwrap();
        let document = serde_json::json!({"state":"ready","workflow":&workflow}).to_string();
        sqlx::query("INSERT OR REPLACE INTO project_onboarding VALUES ('project',?1)")
            .bind(document)
            .execute(&mut db)
            .await
            .unwrap();
        assert!(
            instructions_async(&mut db, root.path(), &project, Role::Build)
                .await
                .unwrap()
                .is_empty()
        );
        let document = serde_json::json!({"state":"done","workflow":&workflow}).to_string();
        sqlx::query("INSERT OR REPLACE INTO project_onboarding VALUES ('project',?1)")
            .bind(document)
            .execute(&mut db)
            .await
            .unwrap();
        for role in [Role::Captain, Role::Specify, Role::Verify] {
            assert!(
                instructions_async(&mut db, root.path(), &project, role)
                    .await
                    .unwrap()
                    .is_empty()
            );
        }
        assert!(
            instructions_async(&mut db, root.path(), &["other".into()], Role::Build)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            instructions_async(&mut db, root.path(), &project, Role::Build)
                .await
                .unwrap()
                .contains("Write a failing test.")
        );
        assert_eq!(
            load(root.path(), project.to_vec(), Role::Build)
                .await
                .unwrap(),
            instructions_async(&mut db, root.path(), &project, Role::Build)
                .await
                .unwrap()
        );
        sqlx::query("UPDATE managed_skills SET enabled=0 WHERE id=?1")
            .bind(&id)
            .execute(&mut db)
            .await
            .unwrap();
        assert!(
            instructions_async(&mut db, root.path(), &project, Role::Build)
                .await
                .unwrap_err()
                .contains("tdd")
        );
        assert!(
            load(root.path(), project.to_vec(), Role::Build)
                .await
                .unwrap_err()
                .contains("tdd")
        );
    }
}
