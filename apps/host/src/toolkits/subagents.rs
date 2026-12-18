//! Host-owned child runs. A preset supplies tools and instructions; the parent supplies a task.
use super::{Grant, Role, bind, bounded, exact};
use crate::{db, projects::git};
use rusqlite::{Connection, Error, OptionalExtension, TransactionBehavior, params};
use sakti_runtime_contract::{RunEvent, RunPurpose, RunRequest, prompts};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::DirBuilderExt, sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, watch},
    time::{Instant, sleep_until},
};
use uuid::Uuid;

const MAX_REPLY: usize = 8192;
const MAX_CHILDREN: usize = 8;
const RUN_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Clone, Copy)]
pub(super) enum Preset {
    General,
    Explore,
}

impl Preset {
    pub(super) fn parse(value: &Value) -> Option<Self> {
        match value.as_str()? {
            "general" => Some(Self::General),
            "explore" => Some(Self::Explore),
            _ => None,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::General => "Subagent",
            Self::Explore => "Explore",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Explore => "explore",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Task {
    project_ids: Vec<String>,
    question: String,
    title: Option<String>,
    handoff: Option<String>,
}

#[derive(Deserialize)]
struct Pin {
    project_id: String,
    commit: String,
}

pub(super) struct Access {
    pub(super) preset: Preset,
    pub(super) parent: Arc<Grant>,
    pins: Vec<Pin>,
}

impl Access {
    pub(super) async fn inspect(
        &self,
        child: &Arc<Grant>,
        name: &str,
        args: &Value,
    ) -> Option<Value> {
        let (path, query) = match name {
            "read_explore_file" if exact(args, &["project_id", "path"]) => {
                (Some(bounded(&args["path"], 512)?.to_owned()), None)
            }
            "find_explore_files" if exact(args, &["project_id", "query"]) => (
                None,
                Some(bounded(&args["query"], 256)?.to_ascii_lowercase()),
            ),
            _ => return None,
        };
        let id = bounded(&args["project_id"], 36)?;
        let pin = self.pins.iter().find(|pin| pin.project_id == id)?;
        let commit = pin.commit.clone();
        let id = id.to_owned();
        let child = child.clone();
        tokio::task::spawn_blocking(move || {
            let db = db::open(child.root.join("host.sqlite3"), db::Policy::Observation).ok()?;
            if !child.current(&db).ok()? {
                return None;
            }
            let (root, common) = db
                .query_row(
                    "SELECT root_path,common_dir FROM projects WHERE project_id=?",
                    [&id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .ok()?;
            let root = std::path::Path::new(&root);
            let mut checkout = git::checkout(root).ok()?;
            if checkout.root != root || checkout.common_dir != std::path::Path::new(&common) {
                return None;
            }
            checkout.commit = commit;
            let candidates = git::candidates(&checkout).ok()?;
            let result = if let Some(path) = path {
                let content = candidates
                    .into_iter()
                    .find(|candidate| candidate.path == path)
                    .and_then(|candidate| git::text(&checkout, &candidate).ok().flatten());
                match content {
                    Some(text) => json!({"project_id":id,"commit":checkout.commit,"path":path,"text":text}),
                    None => json!({"error":"file_unavailable"}),
                }
            } else {
                let query = query?;
                let paths: Vec<_> = candidates
                    .into_iter()
                    .filter(|candidate| candidate.path.to_ascii_lowercase().contains(&query))
                    .take(65)
                    .map(|candidate| candidate.path)
                    .collect();
                json!({"project_id":id,"commit":checkout.commit,"paths": &paths[..paths.len().min(64)],
                    "truncated":paths.len() > 64})
            };
            if !child.current(&db).ok()? {
                return None;
            }
            Some(result)
        })
        .await
        .ok()
        .flatten()
    }
}

struct Run {
    id: String,
    title: String,
    task: Task,
    seed: Value,
    preset: Preset,
}

enum Reservation {
    Replay(Value),
    Start(Run),
}

fn reserve(
    parent: &Grant,
    preset: Preset,
    args: &Value,
    ordinal: Option<u32>,
) -> rusqlite::Result<Reservation> {
    let task: Task = serde_json::from_value(args.clone()).map_err(|_| Error::InvalidQuery)?;
    let (scope, mission, reader) = match &parent.role {
        Role::Plan {
            projects, explore, ..
        } if task
            .project_ids
            .iter()
            .all(|id| projects.iter().any(|(allowed, _)| allowed == id)) =>
        {
            ("plan", None, *explore)
        }
        Role::Leader {
            mission, explore, ..
        } => ("specify", Some(mission.as_str()), *explore),
        Role::Build { mission, ports, .. } => ("build", Some(mission.as_str()), ports.explore),
        _ => return Err(Error::InvalidQuery),
    };
    let key = args.to_string();
    let mut db = db::open(parent.root.join("host.sqlite3"), db::Policy::Delivery)?;
    let recall = |c: &Connection| -> rusqlite::Result<Option<Value>> {
        let saved = c
            .query_row(
                "SELECT id,result_json FROM subagent_runs
             WHERE parent_scope=?1 AND parent_id=?2 AND preset=?3 AND arguments=?4",
                params![scope, parent.operation, preset.key(), key],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()?;
        saved
            .map(|(id, result)| match result {
                Some(raw) => serde_json::from_str(&raw).map_err(|_| Error::InvalidQuery),
                None => Ok(json!({"subagent_id":id,"status":"running"})),
            })
            .transpose()
    };

    if !parent.current(&db)? {
        return Err(Error::InvalidQuery);
    }
    if let Some(result) = recall(&db)? {
        return Ok(Reservation::Replay(result));
    }
    // Git resolution happens outside the writer transaction. Recheck the parent before admission.
    let seed = if task.project_ids.is_empty() {
        json!({"projects":[],"evidence":[]})
    } else {
        reader(
            &db,
            &parent.operation,
            mission,
            &task.project_ids,
            &task.question,
        )?
    };
    if seed.get("error").is_some() {
        return if seed["error"] == "project_not_permitted" {
            Err(Error::InvalidQuery)
        } else {
            Ok(Reservation::Replay(seed))
        };
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !parent.current(&tx)? {
        return Err(Error::InvalidQuery);
    }
    if let Some(result) = recall(&tx)? {
        return Ok(Reservation::Replay(result));
    }
    let count: usize = tx.query_row(
        "SELECT count(*) FROM subagent_runs WHERE parent_scope=? AND parent_id=?",
        params![scope, parent.operation],
        |r| r.get(0),
    )?;
    if count >= MAX_CHILDREN {
        return Ok(Reservation::Replay(json!({"error":"subagent_limit"})));
    }
    let id = Uuid::new_v4().to_string();
    let title = task
        .title
        .clone()
        .unwrap_or_else(|| task.question.chars().take(96).collect());
    let transcript_task = match &task.handoff {
        Some(handoff) => format!("{}\n\nContext from parent:\n{handoff}", task.question),
        None => task.question.clone(),
    };
    tx.execute(
        "INSERT INTO subagent_runs(id,parent_scope,parent_id,parent_ordinal,preset,arguments,title,task,status,started_ms)
         VALUES(?,?,?,?,?,?,?,?,'running',?)",
        params![id,scope,parent.operation,ordinal,preset.key(),key,title,transcript_task,db::activity::now()],
    )?;
    tx.commit()?;
    Ok(Reservation::Start(Run {
        id,
        title,
        task,
        seed,
        preset,
    }))
}

pub(super) async fn delegate(
    parent: &Arc<Grant>,
    preset: Preset,
    args: &Value,
    activity: Option<(db::activity::Scope, u32)>,
) -> Option<Value> {
    let object = args.as_object()?;
    if !object.keys().all(|key| {
        matches!(
            key.as_str(),
            "project_ids" | "question" | "title" | "handoff"
        )
    }) || bounded(&args["question"], 2048).is_none()
        || ["title", "handoff"].into_iter().any(|key| {
            object.contains_key(key)
                && bounded(&args[key], if key == "title" { 128 } else { 4096 }).is_none()
        })
        || !args["project_ids"].as_array().is_some_and(|projects| {
            let mut seen = std::collections::BTreeSet::new();
            projects.len() <= 8
                && (!projects.is_empty() || matches!(preset, Preset::General))
                && projects
                    .iter()
                    .all(|value| bounded(value, 36).is_some_and(|id| seen.insert(id)))
        })
    {
        return None;
    }
    let host = parent.host.clone()?;
    let parent_stop = parent.stop.get()?.clone();
    let (lifetime, observer) = watch::channel(false);
    let parent = parent.clone();
    let args = args.clone();
    // Own the child from reservation through terminal write even if the provider drops the tool call.
    let result = tokio::spawn(async move {
        let reader = parent.clone();
        let reservation = tokio::task::spawn_blocking(move || {
            reserve(&reader, preset, &args, activity.map(|(_, ordinal)| ordinal))
        })
        .await
        .ok()?
        .ok()?;
        match reservation {
            Reservation::Replay(value) => Some(value),
            Reservation::Start(run) => execute(parent, host, parent_stop, observer, run).await,
        }
    })
    .await;
    drop(lifetime);
    result.ok().flatten()
}

async fn execute(
    parent: Arc<Grant>,
    host: super::Harnesses,
    parent_stop: watch::Receiver<bool>,
    lifetime: watch::Receiver<bool>,
    run: Run,
) -> Option<Value> {
    let root = parent.root.clone();
    let id = run.id.clone();
    let (status, reply) = match invoke(parent, host, parent_stop, lifetime, &run).await {
        Some(result) => result,
        None => ("failed", String::new()),
    };
    tracing::debug!(event = "subagent_finished", subagent_id = %id, preset = run.preset.key(), status);
    let result = if status == "completed" {
        json!({"subagent_id":id,"preset":run.preset.key(),
               "status":status,"findings":reply,"projects":run.seed["projects"],"evidence":run.seed["evidence"]})
    } else {
        json!({"subagent_id":id,"status":status,"error":"subagent_unavailable"})
    };
    let stored = result.to_string();
    tokio::task::spawn_blocking(move || {
        let db = db::open(root.join("host.sqlite3"), db::Policy::Delivery)?;
        db.execute(
            "UPDATE subagent_runs SET status=?2,reply=?3,result_json=?4,ended_ms=max(started_ms,?5)
             WHERE id=?1 AND status='running'",
            params![id, status, reply, stored, db::activity::now()],
        )
    })
    .await
    .ok()?
    .ok()
    .filter(|changed| *changed == 1)?;
    Some(result)
}

async fn invoke(
    parent: Arc<Grant>,
    host: super::Harnesses,
    mut parent_stop: watch::Receiver<bool>,
    mut lifetime: watch::Receiver<bool>,
    run: &Run,
) -> Option<(&'static str, String)> {
    if *parent_stop.borrow() || lifetime.has_changed().is_err() || !parent.active().await {
        return Some(("interrupted", String::new()));
    }
    let pins = serde_json::from_value(run.seed["projects"].clone()).ok()?;
    let cwd = parent.root.join(format!("subagent-{}", run.id));
    fs::DirBuilder::new().mode(0o700).create(&cwd).ok()?;
    let selection = parent.selection.clone();
    let port = bind(
        &host,
        &run.id,
        selection.clone(),
        Role::Subagent(Access {
            preset: run.preset,
            parent: parent.clone(),
            pins,
        }),
    );
    let instruction = match run.preset {
        Preset::General => prompts::with_common(prompts::GENERAL_SUBAGENT),
        Preset::Explore => prompts::with_common(prompts::EXPLORE_SUBAGENT),
    };
    let req = RunRequest {
        attempt_id: run.id.clone(),
        selection,
        data_dir: parent.root.clone(),
        cwd: cwd.clone(),
        purpose: RunPurpose::Subagent,
        instructions: format!(
            "{instruction}\n\nPinned Project evidence (JSON): {}",
            run.seed
        ),
        history: Vec::new(),
        prompt: format!("{}\n\n{}", run.title, run.task.question)
            + &run
                .task
                .handoff
                .as_deref()
                .map_or_else(String::new, |context| {
                    format!("\n\nContext from parent:\n{context}")
                }),
    };
    let (stop, cancel) = watch::channel(false);
    let (events, mut output) = mpsc::channel(16);
    let producer = port(req, events, cancel);
    tracing::debug!(event = "subagent_started", subagent_id = %run.id, parent_id = %parent.operation, preset = run.preset.key());
    let fixed_deadline = Instant::now() + RUN_TIMEOUT;
    let consumer = async {
        let mut reply = String::new();
        let mut saved: Option<Instant> = None;
        while let Some(RunEvent::TextDelta(delta)) = output.recv().await {
            let left = MAX_REPLY.saturating_sub(reply.len());
            if left == 0 || delta.is_empty() {
                continue;
            }
            reply.push_str(&delta[..delta.floor_char_boundary(left.min(delta.len()))]);
            if saved.is_none_or(|time| time.elapsed() >= Duration::from_millis(200)) {
                saved = Some(Instant::now());
                let (root, id, text) = (parent.root.clone(), run.id.clone(), reply.clone());
                let _ = tokio::task::spawn_blocking(move || {
                    let db = db::open(root.join("host.sqlite3"), db::Policy::Delivery)?;
                    db.execute(
                        "UPDATE subagent_runs SET reply=?2 WHERE id=?1 AND status='running'",
                        params![id, text],
                    )
                })
                .await;
            }
        }
        reply
    };
    let both = async { tokio::join!(producer, consumer) };
    tokio::pin!(both);
    let mut interrupted = false;
    let (result, reply) = tokio::select! {
        result = &mut both => result,
        _ = async {
            tokio::select! {
                _ = parent_stop.wait_for(|v| *v) => {},
                _ = lifetime.changed() => {},
                _ = sleep_until(fixed_deadline) => {},
            }
        } => {
            interrupted = true;
            stop.send_replace(true);
            both.await
        },
    };
    let _ = fs::remove_dir(cwd);
    if let Err(failure) = &result
        && !interrupted
    {
        tracing::warn!(event = "subagent_runtime_failed", subagent_id = %run.id, code = ?failure.code);
    }
    let status = if interrupted || *parent_stop.borrow() || !parent.active().await {
        "interrupted"
    } else if result.is_ok() && !reply.trim().is_empty() {
        "completed"
    } else {
        "failed"
    };
    Some((status, reply))
}
