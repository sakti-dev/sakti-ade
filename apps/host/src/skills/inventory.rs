use sakti_protocol::LocalSkill;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
};

const MAX_LOCK_BYTES: u64 = 4 * 1024 * 1024;
const MAX_DIRECTORY_ENTRIES: usize = 2_048;

pub(crate) fn roots() -> Vec<PathBuf> {
    let home = absolute_env("HOME");
    let config =
        absolute_env("XDG_CONFIG_HOME").or_else(|| home.as_ref().map(|home| home.join(".config")));
    home.into_iter()
        .map(|home| home.join(".agents"))
        .chain(config.into_iter().map(|config| config.join("agents")))
        .collect()
}

fn absolute_env(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

pub(crate) fn scan(roots: &[PathBuf]) -> io::Result<Vec<(LocalSkill, PathBuf)>> {
    let locks: Vec<_> = roots.iter().map(|root| read_lock(root)).collect();
    let mut entries = BTreeMap::new();
    for (root_index, root) in roots.iter().enumerate() {
        let children = match fs::read_dir(root.join("skills")) {
            Ok(children) => children,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for (index, child) in children.enumerate() {
            if index == MAX_DIRECTORY_ENTRIES {
                return Err(io::Error::new(
                    ErrorKind::InvalidData,
                    "Too many skill entries",
                ));
            }
            let child = child?;
            let name = child.file_name();
            let Some(slug) = name.to_str().filter(|name| {
                !name.starts_with('.') && name.len() <= 255 && !name.chars().any(char::is_control)
            }) else {
                continue;
            };
            let Ok(directory) = child.path().canonicalize() else {
                continue;
            };
            if !fs::symlink_metadata(directory.join("SKILL.md")).is_ok_and(|meta| meta.is_file()) {
                continue;
            }
            let source = locks[root_index]
                .as_ref()
                .and_then(|lock| locked_source(lock, slug))
                .or_else(|| {
                    roots.iter().zip(&locks).find_map(|(other, lock)| {
                        let source = locked_source(lock.as_ref()?, slug)?;
                        match other.join("skills").join(slug).canonicalize() {
                            Ok(path) if path == directory => Some(source),
                            Err(error) if error.kind() == ErrorKind::NotFound => Some(source),
                            _ => None,
                        }
                    })
                });
            if entries
                .get(&directory)
                .is_some_and(|existing: &LocalSkill| {
                    // Prefer a tracked alias, then a stable name independent of directory order.
                    (
                        existing.source.is_some(),
                        std::cmp::Reverse(existing.slug.as_str()),
                    ) >= (source.is_some(), std::cmp::Reverse(slug))
                })
            {
                continue;
            }
            let id = format!(
                "{:x}",
                Sha256::digest(directory.as_os_str().as_encoded_bytes())
            );
            entries.insert(
                directory,
                LocalSkill {
                    id,
                    source,
                    slug: slug.to_owned(),
                    name: slug.to_owned(),
                    enabled: false,
                },
            );
        }
    }
    let mut skills: Vec<_> = entries
        .into_iter()
        .map(|(path, skill)| (skill, path))
        .collect();
    skills.sort_unstable_by(|(a, _), (b, _)| {
        (&a.source, &a.slug, &a.id).cmp(&(&b.source, &b.slug, &b.id))
    });
    Ok(skills)
}

fn read_lock(root: &Path) -> Option<Value> {
    let path = root.join(".skill-lock.json");
    if !fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_LOCK_BYTES)
    {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_LOCK_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_LOCK_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn locked_source(lock: &Value, slug: &str) -> Option<String> {
    let source = lock.get("skills")?.get(slug)?.get("source")?.as_str()?;
    if let Some((owner, repo)) = source.split_once('/')
        && valid_repository(owner, repo)
    {
        return Some(source.to_ascii_lowercase());
    }
    // Git URLs may carry credentials. Keep only credential-free source labels.
    let url = reqwest::Url::parse(source).ok()?;
    (matches!(url.scheme(), "https" | "ssh")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && source.len() <= 256)
        .then(|| url.to_string())
}

fn valid_repository(owner: &str, repo: &str) -> bool {
    !owner.is_empty()
        && owner.len() <= 39
        && owner
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        && !repo.is_empty()
        && repo.len() <= 100
        && repo.bytes().any(|c| c.is_ascii_alphanumeric())
        && repo
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}
