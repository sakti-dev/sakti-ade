//! Resolve scripts only from a prepared Mission worktree.
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use sakti_mission_diff::{WorktreeFiles, WorktreeIdentity, read_worktree_files};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Error, Result, queries};
use crate::db;

#[derive(Clone, Serialize)]
pub(super) struct Script {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(skip)]
    pub cwd: Option<PathBuf>,
}

#[derive(Serialize)]
pub(super) struct Split {
    pub name: String,
    pub script_ids: [String; 2],
}

#[derive(Serialize)]
pub(super) struct Project {
    pub id: String,
    pub name: String,
    pub notice: Option<&'static str>,
    pub directory: Option<PathBuf>,
    pub scripts: Vec<Script>,
    pub splits: Vec<Split>,
    #[serde(skip)]
    pub manager: &'static str,
}

#[derive(Deserialize)]
struct Location {
    common: PathBuf,
    common_id: String,
}

#[derive(Default, Deserialize)]
struct Manifest {
    #[serde(default)]
    scripts: BTreeMap<String, String>,
    #[serde(rename = "packageManager")]
    manager: Option<String>,
    #[serde(default)]
    sakti: Settings,
}

#[derive(Default, Deserialize)]
struct Settings {
    #[serde(default, rename = "scriptGroups")]
    groups: BTreeMap<String, [String; 2]>,
}

fn valid_name(name: &str) -> bool {
    !name.starts_with('-')
        && (1..=96).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b":_.-".contains(&byte))
}

fn manager(root: &Path, manifest: &Manifest) -> Option<&'static str> {
    match manifest
        .manager
        .as_deref()
        .and_then(|value| value.split('@').next())
    {
        Some("bun") => Some("bun"),
        Some("pnpm") => Some("pnpm"),
        Some("yarn") => Some("yarn"),
        Some("npm") => Some("npm"),
        Some(_) => None,
        None if root.join("bun.lock").is_file() || root.join("bun.lockb").is_file() => Some("bun"),
        None if root.join("pnpm-lock.yaml").is_file() => Some("pnpm"),
        None if root.join("yarn.lock").is_file() => Some("yarn"),
        None => Some("npm"),
    }
}

fn identity_matches(path: &Path, identity: &str) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.is_dir() && identity == format!("{}:{}", meta.dev(), meta.ino()))
}

pub(super) async fn catalog(
    root: PathBuf,
    mission_id: String,
    project_id: Option<&str>,
) -> Result<Vec<Project>> {
    if Uuid::parse_str(&mission_id).is_err() {
        return Err(Error::Invalid);
    }
    let mut db = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Observation).await?;
    if !(queries::mission_exists::Query {
        mission_id: &mission_id,
    })
    .run(&mut db)
    .await?
    .present
    {
        return Err(Error::Unknown);
    }
    let rows = queries::list_mission_projects::Query {
        mission_id: &mission_id,
        project_id,
    }
    .run(&mut db)
    .await?;
    drop(db);
    let deadline = Instant::now() + Duration::from_secs(5);
    tokio::task::spawn_blocking(move || {
        rows.into_iter()
            .map(|row| {
                let mut project = Project {
                    id: row.project_id,
                    name: row.name,
                    notice: None,
                    directory: None,
                    scripts: Vec::new(),
                    splits: Vec::new(),
                    manager: "npm",
                };
                if row.state.as_deref() != Some("ready") {
                    project.notice = Some(match row.error.as_deref() {
                        Some("project_unavailable") => "Sakti can’t access the Project checkout.",
                        Some(_) => "Sakti couldn’t prepare a working copy for this Mission.",
                        None => "The Mission’s working copy isn’t ready yet.",
                    });
                    return project;
                }
                let load = || -> Option<WorktreeIdentity> {
                    Uuid::parse_str(&project.id).ok()?;
                    let directory = root
                        .join("missions")
                        .join(&mission_id)
                        .join("worktrees")
                        .join(&project.id);
                    let stamp = row.directory_id.as_deref()?;
                    if directory.as_os_str() != Path::new(row.path.as_deref()?).as_os_str()
                        || !identity_matches(&directory, stamp)
                    {
                        return None;
                    }
                    let (device, inode) = stamp.split_once(':')?;
                    let location: Location = serde_json::from_str(row.location.as_deref()?).ok()?;
                    if !identity_matches(&location.common, &location.common_id) {
                        return None;
                    }
                    Some(WorktreeIdentity {
                        canonical_root: directory,
                        canonical_common_dir: location.common,
                        device: device.parse().ok()?,
                        inode: inode.parse().ok()?,
                        expected_ref: format!("refs/heads/{}", row.branch.as_deref()?),
                        build_base_commit: row.base_commit?,
                    })
                };
                let Some(identity) = load() else {
                    project.notice =
                        Some("Sakti couldn’t read scripts from this Mission’s working copy.");
                    return project;
                };
                populate(project, &identity, deadline)
            })
            .collect()
    })
    .await
    .map_err(|_| Error::Unavailable)
}

pub(super) async fn project_catalog(root: &Path, project: &str) -> Result<Vec<Project>> {
    if Uuid::parse_str(project).is_err() {
        return Err(Error::Invalid);
    }
    let mut db = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Observation).await?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let (name, identity) =
        crate::projects::repository::registered_async(&mut db, project, deadline)
            .await
            .map_err(|error| match error {
                crate::projects::repository::Error::Unknown => Error::Unknown,
                crate::projects::repository::Error::Unavailable => Error::Unavailable,
            })?;
    let project = Project {
        id: project.to_owned(),
        name,
        notice: None,
        directory: None,
        scripts: Vec::new(),
        splits: Vec::new(),
        manager: "npm",
    };
    tokio::task::spawn_blocking(move || vec![populate(project, &identity, deadline)])
        .await
        .map_err(|_| Error::Unavailable)
}

fn populate(mut project: Project, identity: &WorktreeIdentity, deadline: Instant) -> Project {
    let directory = &identity.canonical_root;
    for config in [".agents/sakti.json", ".agents/scripts.json"] {
        let Ok(WorktreeFiles::Text(source)) = read_worktree_files(identity, Some(config), deadline)
        else {
            continue;
        };
        let Some(settings) = crate::projects::settings::Settings::read(&source) else {
            continue;
        };
        project.directory = Some(directory.clone());
        project.scripts = settings
            .scripts
            .into_iter()
            .filter_map(|script| {
                let cwd = directory.join(&script.cwd).canonicalize().ok()?;
                if !cwd.starts_with(directory) || !cwd.is_dir() {
                    return None;
                }
                Some(Script {
                    id: format!("{}:{}", project.id, script.name),
                    name: script.name,
                    command: script.command,
                    cwd: Some(cwd),
                })
            })
            .collect();
        if project.scripts.is_empty() {
            project.notice = Some("No runnable scripts in the Project configuration.");
        }
        return project;
    }
    let manifest = match read_worktree_files(identity, Some("package.json"), deadline) {
        Ok(WorktreeFiles::Text(source)) => serde_json::from_str(&source).ok(),
        Ok(WorktreeFiles::Unreadable) if !directory.join("package.json").exists() => {
            Some(Manifest::default())
        }
        _ => None,
    };
    let Some(manifest) = manifest else {
        project.notice = Some("Sakti could not read scripts from this checkout.");
        return project;
    };
    let package_manager = manager(directory, &manifest);
    project.directory = Some(directory.clone());
    let Some(package_manager) = package_manager else {
        project.notice = Some("This Project uses an unsupported package manager.");
        return project;
    };
    project.manager = package_manager;
    project.scripts = manifest
        .scripts
        .into_keys()
        .filter(|name| valid_name(name))
        .take(128)
        .map(|name| Script {
            id: format!("{}:{name}", project.id),
            command: format!("{package_manager} run {name}"),
            cwd: None,
            name,
        })
        .collect();
    for (name, [left, right]) in manifest.sakti.groups.into_iter().take(32) {
        if !name.trim().is_empty()
            && name.len() <= 96
            && left != right
            && let (Some(left), Some(right)) = (
                project.scripts.iter().find(|script| script.name == left),
                project.scripts.iter().find(|script| script.name == right),
            )
        {
            project.splits.push(Split {
                name,
                script_ids: [left.id.clone(), right.id.clone()],
            });
        }
    }
    if project.scripts.is_empty() {
        project.notice = Some("No package scripts in this Project.");
    }
    project
}
