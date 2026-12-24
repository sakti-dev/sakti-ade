//! Host-owned child runs. A preset supplies tools and instructions; the parent supplies a task.
#[cfg(test)]
use super::{Grant, Role, bind, bounded, exact};
use crate::db;
#[cfg(test)]
use crate::projects::git;
#[cfg(test)]
use reylo::sqlx::{self, Connection as _};
#[cfg(test)]
use sakti_runtime_contract::prompts;
use sakti_runtime_contract::{RunEvent, RunPurpose, RunRequest};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::DirBuilderExt, sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};
use uuid::Uuid;

const MAX_REPLY: usize = 8192;
const MAX_CHILDREN: usize = 8;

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
        let mut db = db::connect_sqlite(&child.root.join("host.sqlite3"), db::Policy::Observation)
            .await
            .ok()?;
        if !child.current_sqlx(&mut db).await.ok()? {
            return None;
        }
        let (root, common): (String, String) =
            sqlx::query_as("SELECT root_path,common_dir FROM projects WHERE project_id=?")
                .bind(&id)
                .fetch_one(&mut db)
                .await
                .ok()?;
        let id_git = id.clone();
        let result = tokio::task::spawn_blocking(move || {
            let root = std::path::Path::new(&root);
            let mut checkout = git::checkout(root).ok()?;
            if checkout.root != root || checkout.common_dir != std::path::Path::new(&common) {
                return None;
            }
            checkout.commit = commit;
            let candidates = git::candidates(&checkout).ok()?;
            if let Some(path) = path {
                let content = candidates
                    .into_iter()
                    .find(|candidate| candidate.path == path)
                    .and_then(|candidate| git::text(&checkout, &candidate).ok().flatten());
                Some(match content {
                    Some(text) => json!({"project_id":id_git,"commit":checkout.commit,"path":path,"text":text}),
                    None => json!({"error":"file_unavailable"}),
                })
            } else {
                let query = query?;
                let paths: Vec<_> = candidates
                    .into_iter()
                    .filter(|candidate| candidate.path.to_ascii_lowercase().contains(&query))
                    .take(65)
                    .map(|candidate| candidate.path)
                    .collect();
                Some(json!({"project_id":id_git,"commit":checkout.commit,"paths": &paths[..paths.len().min(64)],
                    "truncated":paths.len() > 64}))
            }
        })
        .await
        .ok()
        .flatten()?;
        if !child.current_sqlx(&mut db).await.ok()? {
            return None;
        }
        Some(result)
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
async fn reserve(
    parent: &Grant,
    preset: Preset,
    args: &Value,
    ordinal: Option<u32>,
) -> sqlx::Result<Reservation> {
    let invalid = || sqlx::Error::Protocol("invalid subagent reservation".into());
    let task: Task = serde_json::from_value(args.clone()).map_err(|_| invalid())?;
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
        _ => return Err(invalid()),
    };
    let key = args.to_string();
    let mut db =
        db::connect_sqlite(&parent.root.join("host.sqlite3"), db::Policy::Delivery).await?;
    let recall = async |c: &mut sqlx::SqliteConnection| -> sqlx::Result<Option<Value>> {
        let saved: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT id,result_json FROM subagent_runs
             WHERE parent_scope=?1 AND parent_id=?2 AND preset=?3 AND arguments=?4",
        )
        .bind(scope)
        .bind(&parent.operation)
        .bind(preset.key())
        .bind(&key)
        .fetch_optional(c)
        .await?;
        saved
            .map(|(id, result)| match result {
                Some(raw) => serde_json::from_str(&raw).map_err(|_| invalid()),
                None => Ok(json!({"subagent_id":id,"status":"running"})),
            })
            .transpose()
    };

    if !parent.current_sqlx(&mut db).await? {
        return Err(invalid());
    }
    if let Some(result) = recall(&mut db).await? {
        return Ok(Reservation::Replay(result));
    }
    // Git resolution happens outside the writer transaction. Recheck the parent before admission.
    let seed = if task.project_ids.is_empty() {
        json!({"projects":[],"evidence":[]})
    } else {
        reader(
            &mut db,
            &parent.operation,
            mission,
            &task.project_ids,
            &task.question,
        )
        .await?
    };
    if seed.get("error").is_some() {
        return if seed["error"] == "project_not_permitted" {
            Err(invalid())
        } else {
            Ok(Reservation::Replay(seed))
        };
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if !parent.current_sqlx(&mut tx).await? {
        return Err(invalid());
    }
    if let Some(result) = recall(&mut tx).await? {
        return Ok(Reservation::Replay(result));
    }
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM subagent_runs WHERE parent_scope=? AND parent_id=?",
    )
    .bind(scope)
    .bind(&parent.operation)
    .fetch_one(&mut *tx)
    .await?;
    if usize::try_from(count).unwrap_or(usize::MAX) >= MAX_CHILDREN {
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
    let now_ms = i64::try_from(db::activity::now()).map_err(|_| invalid())?;
    sqlx::query(
        "INSERT INTO subagent_runs(id,parent_scope,parent_id,parent_ordinal,preset,arguments,title,task,status,started_ms)
         VALUES(?,?,?,?,?,?,?,?,'running',?)",
    )
    .bind(&id)
    .bind(scope)
    .bind(&parent.operation)
    .bind(ordinal.map(i64::from))
    .bind(preset.key())
    .bind(&key)
    .bind(&title)
    .bind(&transcript_task)
    .bind(now_ms)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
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
        let reservation = reserve(&parent, preset, &args, activity.map(|(_, ordinal)| ordinal))
            .await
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
    let now_ms = i64::try_from(db::activity::now()).ok()?;
    db::write_sqlite(
        &root.join("host.sqlite3"),
        db::Policy::Delivery,
        async move |tx| {
            sqlx::query(
            "UPDATE subagent_runs SET status=?2,reply=?3,result_json=?4,ended_ms=max(started_ms,?5)
             WHERE id=?1 AND status='running'",
        )
        .bind(id)
        .bind(status)
        .bind(reply)
        .bind(stored)
        .bind(now_ms)
        .execute(tx)
        .await
        },
    )
    .await
    .ok()
    .filter(|result| result.rows_affected() == 1)?;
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
        Preset::General => prompts::general_subagent(&run.seed),
        Preset::Explore => prompts::explore_subagent(&run.seed),
    };
    let req = RunRequest {
        attempt_id: run.id.clone(),
        selection,
        data_dir: parent.root.clone(),
        cwd: cwd.clone(),
        purpose: RunPurpose::Subagent,
        instructions: instruction,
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
                if let Ok(mut db) =
                    db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Delivery).await
                {
                    let _ = sqlx::query(
                        "UPDATE subagent_runs SET reply=?2 WHERE id=?1 AND status='running'",
                    )
                    .bind(id)
                    .bind(text)
                    .execute(&mut db)
                    .await;
                }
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
    provider: Option<String>,
    model: Option<String>,
    #[serde(default)]
    background: bool,
}
use super::codemode::{
    CodemodeRegistry,
    port::{CodemodePortConfig, codemode_port_with_session, render_turn_instructions},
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
    run_bound(
        host,
        supervisor,
        parent_scope,
        parent_turn_id,
        parent_selection,
        parent_policy,
        args,
        cancel,
        Arc::new(codemode_port_with_session),
    )
    .await
}
#[cfg(test)]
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
#[cfg(test)]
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
    cancel: watch::Receiver<bool>,
    bind_child: BindChild,
) -> Result<Value, String> {
    run_bound(
        host,
        supervisor,
        parent_scope,
        parent_turn_id,
        parent_selection,
        parent_policy,
        args,
        cancel,
        Arc::new(move |h, id, selection, config, _| bind_child(h, id, selection, config)),
    )
    .await
}

use super::codemode::supervisor::DomainDispatcher;
use crate::plan::native::{NativePlan, PiPreOffer};
use std::path::{Path, PathBuf};
mod continuity;
mod recovery;
pub(crate) use continuity::grant_current_sqlx;
#[cfg_attr(
    test,
    allow(
        unused_imports,
        reason = "Standalone harness tests do not mount the workspace router"
    )
)]
pub(crate) use recovery::{list_workspace_recovery, resume_workspace_recovery};
type SessionBinder = Arc<
    dyn Fn(
            &super::Harnesses,
            &str,
            AgentSelection,
            CodemodePortConfig,
            Option<NativePlan>,
        ) -> sakti_runtime_contract::RunPort
        + Send
        + Sync,
>;

#[allow(
    clippy::too_many_arguments,
    reason = "Provider port and exact immutable assignment are independent"
)]
async fn run_bound(
    host: &super::Harnesses,
    supervisor: &Supervisor,
    parent_scope: Scope,
    parent_turn_id: &str,
    parent_selection: AgentSelection,
    parent_policy: &PathPolicy,
    args: Value,
    cancel: watch::Receiver<bool>,
    bind: SessionBinder,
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
    let background = spec.background;
    if background
        && (spec.preset != "explore" || !matches!(parent_scope, Scope::Plan | Scope::Specify))
    {
        return Err("Background execution is available for Explore from Captain and Leader".into());
    }
    if background && spec.paths.as_ref().is_some_and(|paths| !paths.is_empty()) {
        return Err(
            "Background Explore requires Project scope. Use foreground Explore for external paths."
                .into(),
        );
    }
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
    if ["provider", "model"]
        .into_iter()
        .any(|key| args.get(key).is_some_and(|value| !value.is_string()))
    {
        return Err("invalid_provider_or_model".into());
    }
    let selection = match (spec.provider, spec.model) {
        (None, None) => parent_selection.clone(),
        (Some(provider), Some(model)) => {
            crate::agents::subagent_selection::explicit(&host.root(), provider, model).await?
        }
        _ => return Err("provider_and_model_required".into()),
    };
    let mut db = db::connect_sqlite(&host.root().join("host.sqlite3"), db::Policy::Observation)
        .await
        .map_err(|_| "provider_catalog_unavailable")?;
    if !crate::agents::plan_runtime_enabled(&mut db, &selection.configuration.agent_id)
        .await
        .map_err(|_| "provider_catalog_unavailable")?
    {
        return Err("provider_disabled".into());
    }
    drop(db);
    let parent = parent_turn_id.to_owned();
    let ordinal = CALL_ORDINAL.try_with(|v| *v).ok();
    let conversation = super::codemode::supervisor::PARENT_CONVERSATION
        .try_with(Clone::clone)
        .unwrap_or_default();
    let owner = super::codemode::supervisor::PARENT_DOMAIN
        .try_with(Arc::clone)
        .ok();
    let id = Uuid::new_v4().to_string();
    let (wake, incoming) = mpsc::channel(1);
    let (life, dropped) = watch::channel(false);
    let mut lease = continuity::Live {
        host: host.clone(),
        supervisor: supervisor.clone(),
        id,
        parent_scope,
        parent,
        parent_selection,
        selection,
        args,
        policy,
        parent_policy: Arc::new(parent_policy.clone()),
        owner,
        ordinal,
        conversation,
        cancel,
        dropped,
        wake,
        bind,
        started: db::activity::now(),
    };
    if background {
        // Keep the originating turn fence through admission. A normal Code Mode
        // script exit drops its per-call lease, so admitted background work
        // instead owns a lifetime checked against the durable parent record.
        let op = Uuid::new_v4().to_string();
        match continuity::admit(&lease, &op).await? {
            continuity::Admission::Replay(receipt) => return Ok(receipt),
            continuity::Admission::ProviderDisabled => return Err("provider_disabled".into()),
            continuity::Admission::Start => {}
        }
        let receipt = continuity::background_receipt(&lease.id, "running");
        let (owner_lifetime, detached) = watch::channel(false);
        lease.cancel = detached;
        tokio::spawn(async move {
            let child_id = lease.id.clone();
            let result = continuity::run_admitted(Arc::new(lease), incoming, op).await;
            drop((owner_lifetime, life));
            if let Err(error) = result {
                tracing::warn!(event = "background_subagent_stopped", %child_id, %error);
            }
        });
        return Ok(receipt);
    }
    // Dropping the original foreground call revokes its child.
    let result = tokio::spawn(continuity::run(Arc::new(lease), incoming)).await;
    drop(life);
    result.map_err(|_| "Child supervisor interrupted".to_owned())?
}
