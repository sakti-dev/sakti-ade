//! Host-owned child runs. A preset supplies tools and instructions; the parent supplies a task.
#[cfg(test)]
use super::{Grant, Role, bind, bounded, exact};
use crate::db;
#[cfg(test)]
use crate::projects::git;
#[cfg(test)]
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use rusqlite::{Error, params};
#[cfg(test)]
use sakti_runtime_contract::prompts;
use sakti_runtime_contract::{RunEvent, RunPurpose, RunRequest};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::DirBuilderExt, sync::Arc, time::Duration};
#[cfg(test)]
use tokio::time::sleep_until;
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};
use uuid::Uuid;

const MAX_REPLY: usize = 8192;
const MAX_CHILDREN: usize = 8;
const RUN_TIMEOUT: Duration = Duration::from_secs(90);

#[cfg(test)]
#[derive(Clone, Copy)]
pub(super) enum Preset {
    General,
    Explore,
}

#[cfg(test)]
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

#[cfg(test)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Task {
    project_ids: Vec<String>,
    question: String,
    title: Option<String>,
    handoff: Option<String>,
}

#[cfg(test)]
#[derive(Deserialize)]
struct Pin {
    project_id: String,
    commit: String,
}

#[cfg(test)]
pub(super) struct Access {
    pub(super) preset: Preset,
    pub(super) parent: Arc<Grant>,
    pins: Vec<Pin>,
}

#[cfg(test)]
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

#[cfg(test)]
struct Run {
    id: String,
    title: String,
    task: Task,
    seed: Value,
    preset: Preset,
}

#[cfg(test)]
enum Reservation {
    Replay(Value),
    Start(Run),
}

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChildSpec {
    preset: String,
    task: String,
    projects: Option<Vec<String>>,
    paths: Option<Vec<String>>,
    title: Option<String>,
    handoff: Option<String>,
}
use super::codemode::{
    CodemodeRegistry,
    port::{CodemodePortConfig, codemode_port, render_turn_instructions},
    roles::{CodemodeRole, capabilities},
    supervisor::{CALL_ORDINAL, NoopEvents, Supervisor},
};
use super::workspace::paths::PathPolicy;
use crate::db::activity::Scope;
use sakti_protocol::AgentSelection;

fn child_policy(parent: &PathPolicy, s: &ChildSpec) -> Result<PathPolicy, String> {
    if !capabilities(parent.role).allow_subagents {
        return Err("Subagents cannot spawn nested subagents".into());
    }
    let valid = |v: &str, limit| !v.trim().is_empty() && v.len() <= limit && !v.contains('\0');
    if !valid(&s.task, 2048)
        || s.title.as_deref().is_some_and(|v| !valid(v, 128))
        || s.handoff.as_deref().is_some_and(|v| !valid(v, 4096))
    {
        return Err("Invalid child task".into());
    }
    let mut p = parent.clone();
    p.allowed_external_roots = Some(Vec::new());
    match s.preset.as_str() {
        "general" => {
            if s.projects.as_ref().is_some_and(|v| !v.is_empty())
                || s.paths.as_ref().is_some_and(|v| !v.is_empty())
            {
                return Err("General children have no workspace".into());
            }
            p.role = CodemodeRole::SubagentGeneral;
            p.projects.clear();
        }
        "explore" => {
            p.role = CodemodeRole::SubagentExplore;
            if let Some(ids) = &s.projects {
                if ids.len() > 128
                    || ids
                        .iter()
                        .any(|id| !parent.projects.iter().any(|p| p.project_id == *id))
                {
                    return Err("Project outside parent scope".into());
                }
                p.projects.retain(|m| ids.contains(&m.project_id));
            }
            for m in &parent.projects {
                if !p.projects.iter().any(|x| x.project_id == m.project_id) {
                    p.other_registered_project_roots
                        .push(m.worktree_root.clone());
                }
            }
            let mut roots = Vec::new();
            for raw in s.paths.iter().flatten() {
                if roots.len() >= 16 || !valid(raw, 4096) {
                    return Err("Invalid external scope".into());
                }
                // The parent must already be entitled to the exact absolute path. Canonicalize
                // once; children may not expand a symlink or reach unselected Projects.
                let path = std::path::Path::new(raw);
                if !path.is_absolute() || parent.resolve_read(raw, None).is_err() {
                    return Err("External path denied".into());
                }
                let root = path
                    .canonicalize()
                    .map_err(|_| "External path unavailable")?;
                if p.other_registered_project_roots
                    .iter()
                    .any(|v| root.starts_with(v) || v.starts_with(&root))
                {
                    return Err("Path overlaps ungranted Project".into());
                }
                roots.push(root);
            }
            p.allowed_external_roots = Some(roots);
        }
        _ => return Err("Unknown subagent preset".into()),
    }
    Ok(p)
}
#[allow(
    clippy::too_many_arguments,
    reason = "Shared Wave 3 child admission contract"
)]
pub(crate) async fn run_codemode_subagent(
    host: &super::Harnesses,
    supervisor: &Supervisor,
    parent_scope: Scope,
    parent_turn_id: &str,
    parent_selection: AgentSelection,
    parent_policy: &PathPolicy,
    args: Value,
    cancel: watch::Receiver<bool>,
) -> Result<Value, String> {
    run_child(
        host,
        supervisor,
        parent_scope,
        parent_turn_id,
        parent_selection,
        parent_policy,
        args,
        cancel,
        Arc::new(codemode_port),
    )
    .await
}
pub(crate) type BindChild = Arc<
    dyn Fn(
            &super::Harnesses,
            &str,
            AgentSelection,
            CodemodePortConfig,
        ) -> sakti_runtime_contract::RunPort
        + Send
        + Sync,
>;
#[allow(
    clippy::too_many_arguments,
    reason = "Internal bound runner allows a deterministic provider in acceptance tests"
)]
pub(crate) async fn run_child(
    host: &super::Harnesses,
    supervisor: &Supervisor,
    parent_scope: Scope,
    parent_turn_id: &str,
    parent_selection: AgentSelection,
    parent_policy: &PathPolicy,
    args: Value,
    mut cancel: watch::Receiver<bool>,
    bind_child: BindChild,
) -> Result<Value, String> {
    if matches!(
        parent_policy.role,
        CodemodeRole::SubagentExplore | CodemodeRole::SubagentGeneral
    ) {
        return Err("Subagents cannot spawn nested subagents".into());
    }
    if *cancel.borrow() || cancel.has_changed().is_err() {
        return Err("Parent stopped".into());
    }
    let spec: ChildSpec =
        serde_json::from_value(args.clone()).map_err(|_| "Invalid child arguments")?;
    let policy = Arc::new(child_policy(parent_policy, &spec)?);
    if !matches!(
        (parent_scope, parent_policy.role),
        (Scope::Plan, CodemodeRole::Captain)
            | (Scope::Onboarding, CodemodeRole::ProjectOnboarding)
            | (
                Scope::Specify,
                CodemodeRole::LeaderSpecify | CodemodeRole::LeaderBuild
            )
    ) {
        return Err("Parent scope mismatch".into());
    }
    let deadline = Instant::now() + RUN_TIMEOUT;
    let host = host.clone();
    let supervisor = supervisor.clone();
    let parent = parent_turn_id.to_owned();
    let ordinal = CALL_ORDINAL.try_with(|v| *v).ok();
    let parent_conversation = super::codemode::supervisor::PARENT_CONVERSATION
        .try_with(Clone::clone)
        .ok();
    let fence = super::codemode::supervisor::PARENT_DOMAIN
        .try_with(Arc::clone)
        .ok();
    let (lifetime, mut dropped) = watch::channel(false);
    let owned=tokio::spawn(async move {
        let root=host.root();let id=Uuid::new_v4().to_string();
        let store=root.join("host.sqlite3");let scope=parent_scope.key();
        let started_ms=db::activity::now();
        let title=spec.title.clone().unwrap_or_else(||spec.task.chars().take(96).collect());
        let prompt=spec.handoff.as_deref().map_or_else(||spec.task.clone(),|h|format!("{}\n\nContext from parent:\n{h}",spec.task));
        {
            let (id,store,prompt,stop,title,parent)=(id.clone(),store.clone(),prompt.clone(),cancel.clone(),title.clone(),parent.clone());
            let preset=spec.preset.clone();
            tokio::task::spawn_blocking(move||->Result<(),String>{
                let c=db::open(store,db::Policy::Worker).map_err(|_|"Store unavailable")?;
                let tx=db::begin_immediate(&c).map_err(|_|"Store unavailable")?;
                if *stop.borrow() || stop.has_changed().is_err(){return Err("Parent stopped".into());}
                let n:usize=tx.query_row("SELECT count(*) FROM subagent_runs WHERE parent_scope=? AND parent_id=?",params![scope,parent],|r|r.get(0)).map_err(|_|"Store unavailable")?;
                if n>=MAX_CHILDREN{return Err("subagent_limit".into());}
                tx.execute("INSERT INTO subagent_runs(id,parent_scope,parent_id,parent_ordinal,preset,arguments,title,task,status,started_ms) VALUES(?,?,?,?,?,?,?,?,'running',?)",
                    params![id,scope,parent,ordinal,preset,args.to_string(),title,prompt,started_ms]).map_err(|_|"Duplicate or unavailable child")?;
                tx.commit().map_err(|_|"Store unavailable".into())
            }).await.map_err(|_|"Store unavailable")??;
        }
        if let Some(conv) = &parent_conversation {
            host.ws_publish(
                super::codemode::supervisor::ws_scope(parent_scope),
                conv,
                &parent,
                sakti_protocol::CodemodeWsEvent::SubagentUpdated {
                    ordinal,
                    run: sakti_protocol::SubagentRun {
                        id: id.clone(),
                        preset: spec.preset.clone(),
                        title: title.clone(),
                        task: prompt.clone(),
                        reply: String::new(),
                        status: sakti_protocol::ToolStatus::Running,
                        started_ms,
                        ended_ms: None,
                    },
                },
            );
        }
        let cwd=root.join(format!("subagent-{id}"));
        let started=fs::DirBuilder::new().mode(0o700).create(&cwd).is_ok();
        let (status,reply,truncated)=if started {
            let cfg=CodemodePortConfig {scope:Scope::Subagent,conversation_id:id.clone(),turn_id:id.clone(),policy,registry:Arc::new(CodemodeRegistry::default()),domain:fence.map(|parent|Arc::new(ParentFence(parent)) as Arc<dyn super::codemode::supervisor::DomainDispatcher>),index:None,events:Arc::new(NoopEvents),supervisor};
            let instructions=render_turn_instructions(&cfg,"sakti_codemode");
            let port=bind_child(&host,&id,parent_selection.clone(),cfg);
            let req=RunRequest{attempt_id:id.clone(),data_dir:root,cwd:cwd.clone(),selection:parent_selection,purpose:RunPurpose::Subagent,history:vec![],instructions,prompt:prompt.clone()};
            let (tx,mut rx)=mpsc::channel(16);let (stop,token)=watch::channel(false);
            let producer=port(req,tx,token);
            let drain=async {
                let mut reply=String::new();let mut n=0;let mut cut=false;let mut saved:Option<Instant>=None;
                while let Some(RunEvent::TextDelta(delta))=rx.recv().await {
                    for c in delta.chars(){if n>=MAX_REPLY{cut=true;break;}reply.push(c);n+=1;}
                    if saved.is_none_or(|last|last.elapsed()>=Duration::from_millis(200)){
                        saved=Some(Instant::now());let (store,id,reply)=(store.clone(),id.clone(),reply.clone());
                        let _=tokio::task::spawn_blocking(move||{let db=db::open(store,db::Policy::Delivery)?;
                            db.execute("UPDATE subagent_runs SET reply=?2 WHERE id=?1 AND status='running'",params![id,reply])
                        }).await;
                    }
                }(reply,cut)
            };
            let both=async{tokio::join!(producer,drain)};tokio::pin!(both);
            let (aborted,(done,(reply,truncated)))=tokio::select!{ biased;
                _=async { drop(cancel.wait_for(|v| *v).await); }=>{stop.send_replace(true);(true,both.await)},
                _=dropped.changed()=>{stop.send_replace(true);(true,both.await)},
                _=tokio::time::sleep_until(deadline)=>{stop.send_replace(true);(true,both.await)},
                result=&mut both=>(false,result),
            };
            let _=fs::remove_dir(&cwd);
            (if aborted{"interrupted"}else if done.is_ok() && !reply.trim().is_empty(){"completed"}else{"failed"},reply,truncated)
        }else{("failed",String::new(),false)};
        let value=json!({"summary":reply,"child_run_id":id,"truncated":truncated});
        let stored=value.to_string();
        let ended_ms=db::activity::now().max(started_ms);
        let (done_id,done_reply)=(id.clone(),reply.clone());
        tokio::task::spawn_blocking(move||->rusqlite::Result<()> {
            let c=db::open(store,db::Policy::Delivery)?;let tx=db::begin_immediate(&c)?;
            db::activity::finish(&tx,Scope::Subagent,&done_id)?;
            if tx.execute("UPDATE subagent_runs SET status=?2,reply=?3,result_json=?4,ended_ms=max(started_ms,?5) WHERE id=?1 AND status='running'",params![done_id,status,done_reply,stored,ended_ms])?!=1{return Err(Error::InvalidQuery);}
            tx.commit()
        }).await.map_err(|_|"Child receipt unavailable")?.map_err(|_|"Child receipt unavailable")?;
        if let Some(conv) = &parent_conversation {
            host.ws_publish(
                super::codemode::supervisor::ws_scope(parent_scope),
                conv,
                &parent,
                sakti_protocol::CodemodeWsEvent::SubagentUpdated {
                    ordinal,
                    run: sakti_protocol::SubagentRun {
                        id,
                        preset: spec.preset,
                        title,
                        task: prompt,
                        reply,
                        status: if status == "completed" {
                            sakti_protocol::ToolStatus::Completed
                        } else if status == "interrupted" {
                            sakti_protocol::ToolStatus::Interrupted
                        } else {
                            sakti_protocol::ToolStatus::Failed
                        },
                        started_ms,
                        ended_ms: Some(ended_ms),
                    },
                },
            );
        }
        if status=="completed"{Ok(value)}else{Err(format!("Child {status}"))}
    }).await;
    drop(lifetime);
    owned.map_err(|_| "Child supervisor interrupted".to_string())?
}

struct ParentFence(Arc<dyn super::codemode::supervisor::DomainDispatcher>);
impl super::codemode::supervisor::DomainDispatcher for ParentFence {
    fn names(&self, _: CodemodeRole) -> Vec<String> {
        vec![]
    }
    fn current(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + '_>> {
        self.0.current()
    }
    fn dispatch<'a>(
        &'a self,
        _: CodemodeRole,
        _: &'a str,
        _: Value,
        _: watch::Receiver<bool>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send + 'a>>
    {
        Box::pin(async { Err("No child domain tools".into()) })
    }
}
