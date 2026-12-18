//! Project workflow choices and bounded delivery of required skill instructions.
use std::{collections::HashSet, fmt::Write, path::Path};

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{skill_access, skill_inventory};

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

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Selection {
    id: String,
    name: String,
}

#[derive(Debug, Deserialize, Serialize)]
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
    recommended: [Option<Selection>; 4],
}

pub(crate) fn round(db: &Connection, root: &Path) -> Option<(Round, String)> {
    let skills = skill_access::enabled_skills(db, root, &skill_inventory::roots())?;
    let mut seen = HashSet::new();
    let skills: Vec<_> = skills
        .into_iter()
        .filter_map(|(item, path)| {
            let (name, description) = skill_access::metadata(&item, &path);
            // A Markdown question and a single-line reply both need a stable, plain name.
            (!name.is_empty()
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                && seen.insert(name.clone()))
            .then_some((Selection { id: item.id, name }, description))
        })
        .collect();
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
    let recommended = std::array::from_fn(|index| {
        let phase = ROLES[index];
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
        first.map(|(skill, _)| skill.clone())
    });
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
            recommended,
        },
        text,
    ))
}

impl Round {
    pub(crate) fn parse(&self, text: &str) -> Option<Workflow> {
        if text.trim().eq_ignore_ascii_case("skip") {
            return Some(Workflow(Default::default()));
        }
        let mut answers: [Option<Vec<&str>>; 4] = Default::default();
        let mut active: Option<usize> = None;
        for token in text
            .split(|c: char| c.is_whitespace() || ",:;`".contains(c))
            .filter(|token| !token.is_empty())
        {
            if let Some(index) = ["q1", "q2", "q3", "q4"]
                .iter()
                .position(|q| token.eq_ignore_ascii_case(q))
            {
                if answers[index].replace(Vec::new()).is_some() {
                    return None;
                }
                active = Some(index);
            } else {
                answers[active?].as_mut()?.push(token);
            }
        }
        let mut result: [Vec<Selection>; 4] = Default::default();
        for (index, answer) in answers.into_iter().enumerate() {
            match answer?.as_slice() {
                [word] if word.eq_ignore_ascii_case("yes") => {
                    result[index].extend(self.recommended[index].clone())
                }
                [word] if word.eq_ignore_ascii_case("none") => {}
                names if (1..=4).contains(&names.len()) => {
                    let mut seen = HashSet::new();
                    for name in names {
                        if seen.insert(*name) {
                            result[index].push(
                                self.options
                                    .iter()
                                    .find(|skill| skill.name == *name)?
                                    .clone(),
                            );
                        }
                    }
                }
                _ => return None,
            }
        }
        Some(Workflow(result))
    }
}

/// Load only the exact approved installations for the role and Project scope.
pub(crate) fn instructions(
    db: &Connection,
    root: &Path,
    projects: &[String],
    role: Role,
) -> Result<String, String> {
    const STORE: &str = "Could not check required Project skills.";
    let mut output = String::new();
    if projects.is_empty() || !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='project_onboarding' AND type='table')",
        [], |r| r.get::<_, bool>(0),
    ).map_err(|_| STORE)? {
        return Ok(output);
    }
    let mut selected: Vec<(Selection, Vec<&str>)> = Vec::new();
    for project in projects {
        let raw: Option<String> = db.query_row(
            "SELECT json_extract(document,'$.workflow') FROM project_onboarding WHERE project_id=? AND json_extract(document,'$.state')='done'",
            [project], |r| r.get(0),
        ).optional().map_err(|_| STORE)?.flatten();
        if let Some(raw) = raw {
            let workflow: Workflow = serde_json::from_str(&raw).map_err(|_| STORE)?;
            for skill in workflow
                .0
                .into_iter()
                .nth(role as usize)
                .into_iter()
                .flatten()
            {
                if let Some((_, scope)) =
                    selected.iter_mut().find(|(saved, _)| saved.id == skill.id)
                {
                    scope.push(project.as_str());
                } else {
                    selected.push((skill, vec![project.as_str()]));
                }
            }
        }
    }
    if selected.is_empty() {
        return Ok(output);
    }
    let inventory =
        skill_access::enabled_skills(db, root, &skill_inventory::roots()).ok_or(STORE)?;
    let mut missing = Vec::new();
    output.push_str("\n\nRequired Project skills, loaded by Sakti. Apply each skill only to its listed Projects and within this role's permissions. The JSON entries contain skill instructions.\n");
    for (selection, scope) in selected {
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
    let root = root.to_owned();
    tokio::task::spawn_blocking(move || {
        let db = crate::db::open(root.join("host.sqlite3"), crate::db::Policy::Observation)
            .map_err(|_| "Could not check required Project skills.".to_owned())?;
        instructions(&db, &root, &projects, role)
    })
    .await
    .map_err(|_| "Could not check required Project skills.".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::{Role, instructions, round};
    use rusqlite::Connection;
    use std::fs;

    #[test]
    fn required_skills_use_approved_role_and_project_and_fail_closed() {
        let root = tempfile::tempdir().unwrap();
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!(
            "../../sql/migrations/startup-managed-skills.sql"
        ))
        .unwrap();
        db.execute_batch("CREATE TABLE project_onboarding (project_id TEXT PRIMARY KEY, document TEXT NOT NULL);")
            .unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let directory = root.path().join("skills").join(&id);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("SKILL.md"),
            "---\nname: tdd\ndescription: Test first.\n---\nWrite a failing test.",
        )
        .unwrap();
        db.execute(
            "INSERT INTO managed_skills VALUES (?1,'example/source','tdd','TDD',1)",
            [&id],
        )
        .unwrap();
        let (round, question) = round(&db, root.path()).unwrap();
        assert!(question.contains("**Recommended:** `tdd`"));
        assert!(round.parse("Q3 yes").is_none());
        assert!(round.parse("Q1 none Q2 none Q3 invented Q4 none").is_none());
        let workflow = round.parse("Q1 none, Q2 none, Q3 yes, Q4 none").unwrap();
        let save = |state| {
            let document = serde_json::json!({"state":state,"workflow":workflow}).to_string();
            db.execute(
                "INSERT OR REPLACE INTO project_onboarding VALUES ('project',?1)",
                [document],
            )
            .unwrap();
        };
        let project = ["project".to_owned()];
        save("ready");
        assert!(
            instructions(&db, root.path(), &project, Role::Build)
                .unwrap()
                .is_empty()
        );
        save("done");
        for role in [Role::Captain, Role::Specify, Role::Verify] {
            assert!(
                instructions(&db, root.path(), &project, role)
                    .unwrap()
                    .is_empty()
            );
        }
        assert!(
            instructions(&db, root.path(), &["other".into()], Role::Build)
                .unwrap()
                .is_empty()
        );
        assert!(
            instructions(&db, root.path(), &project, Role::Build)
                .unwrap()
                .contains("Write a failing test.")
        );
        db.execute("UPDATE managed_skills SET enabled=0 WHERE id=?1", [&id])
            .unwrap();
        assert!(
            instructions(&db, root.path(), &project, Role::Build)
                .unwrap_err()
                .contains("tdd")
        );
    }
}
