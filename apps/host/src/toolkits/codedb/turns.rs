//! Host-owned indexes shared by authorized Code Mode turns.
use super::super::codedb::{
    Failure, Result,
    backend::Broker,
    schema::Call,
    scope::{Scope, checkout_identity},
};
use super::{
    codemode::supervisor::{LocalIndex, Reply},
    workspace::paths::ProjectMount,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    sync::{Mutex as AsyncMutex, Semaphore},
    task::JoinSet,
    time::timeout,
};

const MAX_VIEWS: usize = 16;
const MAX_SCANS: usize = 4;
const IDLE: Duration = Duration::from_secs(120);
pub(crate) const WAIT: Duration = Duration::from_secs(30);
const QUERY: Duration = Duration::from_secs(12);

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    root: PathBuf,
    commit: Option<String>,
    identity: String,
}
type View = Arc<AsyncMutex<Option<Broker>>>;

pub(crate) struct Indexes {
    views: Mutex<BTreeMap<Key, (Instant, View)>>,
    scans: Semaphore,
}

impl Default for Indexes {
    fn default() -> Self {
        Self {
            views: Mutex::default(),
            scans: Semaphore::new(MAX_SCANS),
        }
    }
}

impl Indexes {
    fn view(self: &Arc<Self>, key: &Key) -> Result<View> {
        let mut views = self.views.lock().map_err(|_| Failure::Unavailable)?;
        views.retain(|old, (at, slot)| {
            Arc::strong_count(slot) > 1
                || (at.elapsed() < IDLE
                    && (old == key || old.root != key.root || old.commit != key.commit))
        });
        if let Some((at, slot)) = views.get_mut(key) {
            *at = Instant::now();
            return Ok(slot.clone());
        }
        if views.len() >= MAX_VIEWS {
            let oldest = views
                .iter()
                .filter(|(_, (_, view))| Arc::strong_count(view) == 1)
                .min_by_key(|(_, (at, _))| *at)
                .map(|(key, _)| key.clone())
                .ok_or(Failure::Busy)?;
            views.remove(&oldest);
        }
        let slot = Arc::new(AsyncMutex::new(None));
        views.insert(key.clone(), (Instant::now(), slot.clone()));
        let cache = Arc::downgrade(self);
        let indexed_view = Arc::downgrade(&slot);
        let key = key.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(IDLE).await;
                let Some(cache) = cache.upgrade() else { break };
                let Ok(mut views) = cache.views.lock() else {
                    break;
                };
                let Some((at, view)) = views.get(&key) else {
                    break;
                };
                if !indexed_view.ptr_eq(&Arc::downgrade(view)) {
                    break;
                }
                if at.elapsed() >= IDLE && Arc::strong_count(view) == 1 {
                    views.remove(&key);
                    break;
                }
            }
        });
        Ok(slot)
    }

    pub(crate) fn clear(&self) {
        if let Ok(mut views) = self.views.lock() {
            views.clear();
        }
    }

    pub(crate) fn bind(
        self: &Arc<Self>,
        data: &Path,
        projects: &[ProjectMount],
    ) -> std::result::Result<Arc<TurnIndex>, String> {
        let mut views = BTreeMap::new();
        for project in projects {
            let root = if project.pinned_commit.is_some() {
                project
                    .worktree_root
                    .canonicalize()
                    .map_err(|_| label(Failure::Scope))?
            } else {
                project.worktree_root.clone()
            };
            let commit = project.pinned_commit.clone();
            let identity = checkout_identity(data, &root, commit.as_deref()).map_err(label)?;
            let key = Key {
                root,
                commit,
                identity,
            };
            if let Some(old) = views.insert(
                project.worktree_root.clone(),
                (
                    project.project_id.clone(),
                    key.clone(),
                    self.view(&key).map_err(label)?,
                ),
            ) && old.1 != key
            {
                return Err("ambiguous_index_source".into());
            }
        }
        Ok(Arc::new(TurnIndex {
            indexes: self.clone(),
            data: data.to_owned(),
            views,
        }))
    }
}

pub(crate) struct TurnIndex {
    indexes: Arc<Indexes>,
    data: PathBuf,
    views: BTreeMap<PathBuf, (String, Key, View)>,
}

fn label(failure: Failure) -> String {
    match failure {
        Failure::Unavailable => "index_unavailable",
        Failure::Busy => "index_busy",
        Failure::Cold => "index_not_ready",
        Failure::Stale => "index_source_changed",
        Failure::Scope => "index_scope_invalid",
        Failure::Timeout => "index_timeout",
    }
    .into()
}

impl TurnIndex {
    pub(crate) async fn prepare(self: &Arc<Self>) -> std::result::Result<(), (String, String)> {
        let mut tasks = JoinSet::new();
        for (project, key, slot) in self.views.values().cloned() {
            let index = self.clone();
            tasks.spawn(async move {
                // This shared preparation continues for other callers if this turn stops waiting.
                let task = tokio::spawn(async move { index.access(&key, &slot, None).await });
                match task.await {
                    Ok(Ok(_)) => Ok(()),
                    Ok(Err(reason)) => Err((project, label(reason))),
                    Err(_) => Err((project, label(Failure::Unavailable))),
                }
            });
        }
        while let Some(result) = tasks.join_next().await {
            result.map_err(|_| (String::new(), label(Failure::Unavailable)))??;
        }
        Ok(())
    }

    async fn access(&self, key: &Key, slot: &View, call: Option<Call>) -> Result<Option<String>> {
        timeout(if call.is_some() { QUERY } else { WAIT }, async {
            let mut slot = slot.lock().await;
            if checkout_identity(&self.data, &key.root, key.commit.as_deref())? != key.identity {
                return Err(Failure::Stale);
            }
            let mut broker = match slot.take() {
                Some(broker) => broker,
                None => {
                    let key = key.clone();
                    let data = self.data.clone();
                    let scope = tokio::task::spawn_blocking(move || {
                        let scope = Scope::authorized(&data, &key.root, key.commit, pinned)?;
                        if scope.stamp != key.identity {
                            return Err(Failure::Stale);
                        }
                        Ok(scope)
                    })
                    .await
                    .map_err(|_| Failure::Unavailable)??;
                    Broker::new(Some(scope))
                }
            };
            // Both warm and cold calls may rescan when an external edit changed the view.
            let _permit = self
                .indexes
                .scans
                .acquire()
                .await
                .map_err(|_| Failure::Unavailable)?;
            let result = match call {
                Some(call) => broker.call(call, None).await.map(Some),
                None => broker.prepare().await.map(|()| None),
            };
            if result.is_ok() {
                *slot = Some(broker);
            }
            result
        })
        .await
        .map_err(|_| Failure::Timeout)?
    }
}

impl LocalIndex for TurnIndex {
    fn query<'a>(&'a self, root: &'a Path, tool: &'a str, args: Value) -> Reply<'a> {
        Box::pin(async move {
            let (_, key, slot) = self.views.get(root).ok_or("index_scope_invalid")?;
            let call =
                Call::parse(&json!({"name":tool,"arguments":args})).ok_or("invalid_index_query")?;
            let text = self.access(key, slot, Some(call)).await.map_err(label)?;
            Ok(json!({ "text": text }))
        })
    }
}

fn pinned(root: &Path, commit: &str, source: &Path) -> Result<BTreeSet<String>> {
    use super::super::codedb::evidence::{allowed_path, safe_text};
    use super::workspace::git;
    let indexable_evidence = |path: &str, text: &str| allowed_path(path) && safe_text(text);
    use super::super::codedb::view::{FILE_BYTES, MAX_FILES, TOTAL_BYTES, allowed};

    let entries = git::tree(root, commit, "", true).map_err(|_| Failure::Unavailable)?;
    if entries.len() > MAX_FILES {
        return Err(Failure::Unavailable);
    }
    let entries: Vec<_> = entries
        .into_iter()
        .filter(|entry| {
            entry.kind == "file"
                && allowed(&entry.name)
                && indexable_evidence(&entry.name, "")
                && entry.size.is_some_and(|size| size as u64 <= FILE_BYTES)
        })
        .collect();
    let mut files = BTreeSet::new();
    let mut total = 0;
    let deadline = Instant::now() + QUERY;
    for batch in entries.chunks(8) {
        if Instant::now() >= deadline {
            return Err(Failure::Timeout);
        }
        total += batch.iter().filter_map(|entry| entry.size).sum::<usize>() as u64;
        if total > TOTAL_BYTES {
            return Err(Failure::Unavailable);
        }
        for (entry, bytes) in batch.iter().zip(
            git::blobs(root, batch, 8 * (FILE_BYTES as usize + 100), deadline)
                .map_err(|_| Failure::Unavailable)?,
        ) {
            let Ok(text) = std::str::from_utf8(&bytes) else {
                continue;
            };
            if !indexable_evidence(&entry.name, text) {
                continue;
            }
            let target = source.join(&entry.name);
            fs::create_dir_all(target.parent().ok_or(Failure::Scope)?)?;
            File::create_new(target)?.write_all(&bytes)?;
            files.insert(entry.name.clone());
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    fn git(root: &Path, args: &[&str]) -> String {
        let result = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .expect("git");
        assert!(result.status.success(), "{args:?}: {:?}", result.stderr);
        String::from_utf8(result.stdout)
            .expect("git stdout")
            .trim()
            .into()
    }

    fn mount(root: &Path, name: &str, pin: Option<String>) -> ProjectMount {
        ProjectMount {
            project_id: name.into(),
            name: name.into(),
            worktree_root: root.to_owned(),
            pinned_commit: pin,
        }
    }

    #[tokio::test]
    #[ignore = "requires the pinned CodeDB binary from the Nix development shell and Landlock"]
    async fn pinned_binary_prepares_distinct_views_and_refreshes_live_edits() {
        let temp = tempfile::tempdir().expect("scratch");
        let data = temp.path().canonicalize().expect("canonical scratch");
        let main = data.join("main");
        let other = data.join("other");
        fs::create_dir(&main).expect("repo directory");
        git(&main, &["init", "-q"]);
        fs::write(
            main.join("code.ts"),
            "export function PinnedSymbol() { return 1; }\n",
        )
        .unwrap();
        fs::write(
            main.join(".env.secret"),
            "export function HiddenSymbol() {}\n",
        )
        .unwrap();
        git(&main, &["add", "."]);
        git(
            &main,
            &[
                "-c",
                "user.name=Sakti",
                "-c",
                "user.email=sakti@example.invalid",
                "commit",
                "-qm",
                "initial",
            ],
        );
        let pin = git(&main, &["rev-parse", "HEAD"]);
        git(
            &main,
            &["worktree", "add", "--detach", other.to_str().unwrap(), &pin],
        );
        fs::write(
            main.join("code.ts"),
            "export function MainSymbol() { return 2; }\n",
        )
        .unwrap();
        fs::write(
            other.join("code.ts"),
            "export function OtherSymbol() { return 3; }\n",
        )
        .unwrap();

        let indexes = Arc::new(Indexes::default());
        let live = indexes
            .bind(
                &data,
                &[mount(&main, "main", None), mount(&other, "other", None)],
            )
            .unwrap();
        live.prepare().await.unwrap();
        let explain = |name| json!({"name":name});
        let out = live
            .query(&main, "codedb_explain", explain("MainSymbol"))
            .await
            .unwrap();
        assert!(
            out["text"]
                .as_str()
                .unwrap()
                .contains("function MainSymbol")
        );
        let out = live
            .query(&other, "codedb_explain", explain("OtherSymbol"))
            .await
            .unwrap();
        assert!(
            out["text"]
                .as_str()
                .unwrap()
                .contains("function OtherSymbol")
        );
        let out = live
            .query(&other, "codedb_explain", explain("MainSymbol"))
            .await
            .unwrap();
        assert!(
            !out["text"]
                .as_str()
                .unwrap()
                .contains("function MainSymbol")
        );
        fs::write(
            other.join("code.ts"),
            "export function FreshSymbol() { return 4; }\n",
        )
        .unwrap();
        let out = live
            .query(&other, "codedb_explain", explain("FreshSymbol"))
            .await
            .unwrap();
        assert!(
            out["text"]
                .as_str()
                .unwrap()
                .contains("function FreshSymbol")
        );

        let bare_view = main.join(".git");
        let frozen = indexes
            .bind(&data, &[mount(&bare_view, "frozen", Some(pin))])
            .unwrap();
        frozen.prepare().await.unwrap();
        let out = frozen
            .query(&bare_view, "codedb_explain", explain("PinnedSymbol"))
            .await
            .unwrap();
        assert!(
            out["text"]
                .as_str()
                .unwrap()
                .contains("function PinnedSymbol")
        );
        for outside in ["MainSymbol", "HiddenSymbol"] {
            let out = frozen
                .query(&bare_view, "codedb_explain", explain(outside))
                .await
                .unwrap();
            assert!(
                !out["text"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("function {outside}"))
            );
        }
        let empty = data.join("empty");
        fs::create_dir(&empty).unwrap();
        git(&empty, &["init", "-q"]);
        let empty_index = indexes
            .bind(&data, &[mount(&empty, "empty", None)])
            .unwrap();
        empty_index.prepare().await.unwrap();
    }
}
