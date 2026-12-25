//! Joined Host adapter: provider receives one capability, never paths, commands,
//! alternate credentials, or free-form lifecycle authority.
use sakti_runtime_contract::prompts::tools as tool_prompts;
#[path = "leader_native.rs"]
mod native;
#[path = "leader_recovery.rs"]
mod recovery;

use super::leader_rework::{Rework, ReworkMap};
use crate::{
    agents::Agents,
    builds::{self, Builds},
    db,
    harnesses::{
        Harnesses,
        toolkits::{
            codemode::{
                CodemodeRegistry,
                approvals::{ApprovalBroker, ApprovalContext, parse_mode},
                catalog::{
                    WORKER_OBSERVATION_TOOLS, manage_script_doc, provider_list_doc,
                    worker_observation_doc,
                },
                declarations::ToolDoc,
                port::{self, CodemodePortConfig},
                roles::CodemodeRole,
                supervisor::{DomainDispatcher, NoopEvents, Supervisor},
            },
            workspace::paths::{PathPolicy, ProjectMount},
        },
    },
    lifecycle_contract::{SliceDeclaration, valid_worker},
    missions::specify::{
        self, UnifiedTurn,
        unified::{self, LeaderPhase, Stamp},
    },
    work_slices,
    workers::chat,
};
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_protocol::AgentSelection;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::{Arc, Weak},
};
use tokio::sync::watch;
type Result<T> = std::result::Result<T, String>;
pub(crate) type CheckAgent = Arc<
    dyn Fn(AgentSelection) -> Pin<Box<dyn Future<Output = Result<AgentSelection>> + Send>>
        + Send
        + Sync,
>;
type Reply<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;
fn db_err_sqlx(_: sqlx::Error) -> String {
    "leader_state_unavailable".into()
}
#[derive(Clone)]
struct Run {
    host: Harnesses,
    supervisor: Supervisor,
    builds: Weak<Builds>,
    validate_agent: CheckAgent,
    turn: Arc<UnifiedTurn>,
    root: PathBuf,
    policy: Arc<PathPolicy>,
    mount_ids: Vec<(PathBuf, String)>,
    dynamic_mounts: Arc<std::sync::Mutex<Vec<(ProjectMount, String)>>>,
    stamp: Stamp,
    source: String,
    freeze_projects: BTreeMap<String, String>,
    scope: bool,
    initial_mode: crate::lifecycle_contract::PermissionMode,
    gate: Arc<tokio::sync::Mutex<bool>>,
    rework: Option<Arc<Rework>>,
}
impl Run {
    fn describe_bash_after_mount_change(&self, mut receipt: Value) -> Value {
        // Recompute *after* changing dynamic_mounts and releasing its mutex. This
        // receipt is evidence for the model, never a lease or permission.
        if self.approval_context().is_some()
            && let Some(fields) = receipt.as_object_mut()
        {
            let effective = self.effective_policy(&self.policy);
            fields.insert(
                "bash_environment".into(),
                json!(port::bash_environment(&effective)),
            );
        }
        receipt
    }

    fn mounts_current(&self) -> bool {
        let dynamic_ok = self
            .dynamic_mounts
            .lock()
            .map(|mounts| {
                mounts.iter().all(|(m, id)| {
                    builds::git::exact(&m.worktree_root).is_ok()
                        && builds::git::stamp(&m.worktree_root).is_ok_and(|s| s == *id)
                })
            })
            .unwrap_or(false);
        dynamic_ok
            && self.mount_ids.iter().all(|(p, id)| {
                builds::git::exact(p).is_ok() && builds::git::stamp(p).is_ok_and(|s| s == *id)
            })
    }

    async fn current_sqlx(&self, db: &mut SqliteConnection) -> sqlx::Result<bool> {
        let t = &self.turn;
        let selection = serde_json::to_string(&t.turn.selection)
            .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
        let live: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM specify_turns t JOIN mission_approvals a USING(mission_id)
          WHERE t.turn_id=? AND t.mission_id=? AND a.conversation_id=? AND t.state='running' AND t.cancel_requested=0 AND t.selection=?)",
        )
        .bind(&t.turn.turn_id)
        .bind(&t.mission.mission_id)
        .bind(&t.mission.conversation_id)
        .bind(&selection)
        .fetch_one(&mut *db)
        .await?;
        if self.source == "graph"
            && !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM slice_generations WHERE build_id=? AND operation_id=? AND state='planning')",
            )
            .bind(&self.stamp.build)
            .bind(&t.turn.turn_id)
            .fetch_one(&mut *db)
            .await?
        {
            return Ok(false);
        }
        if let Some(grant) = &self.rework
            && !grant.current_sqlx(db, &t.turn.turn_id, &selection).await?
        {
            return Ok(false);
        }
        Ok(live
            && unified::stamp_sqlx(db, &t.mission.mission_id).await? == self.stamp
            && self.mounts_current())
    }

    async fn db_sqlx(&self) -> sqlx::Result<SqliteConnection> {
        db::connect_sqlite(&self.root.join("host.sqlite3"), db::Policy::Delivery).await
    }
    fn names(&self) -> Vec<&'static str> {
        let mut names = vec!["skill.read", "skill.list"];
        if !self.scope {
            return names;
        }
        if self.stamp.merge_fenced {
            return names;
        }
        names.extend(WORKER_OBSERVATION_TOOLS);
        if self.rework.is_some() {
            names.extend([
                "work_slice.propose_rework",
                "work_slice.report_scope_hold",
                "verify.request_evidence",
            ]);
            return names;
        }
        if matches!(self.stamp.delivery_phase.as_str(), "verify" | "in_review")
            && self.source == "human"
        {
            names.push("work_slice.propose_adjustment");
            return names;
        }
        match self.stamp.phase {
            LeaderPhase::Specify => {
                names.extend(["specify.propose", "provider.list", "subagent.run"]);
                if self.stamp.revision > 0 {
                    names.push("specify.submit")
                }
            }
            LeaderPhase::Build | LeaderPhase::ConflictRecovery => {
                if self.stamp.active {
                    names.extend([
                        "provider.list",
                        "subagent.run",
                        "script.manage",
                        "orchestration.status",
                        "worker.message",
                        "work_slice.manage",
                    ]);
                    if self.source == "graph" {
                        names.push("orchestration.launch");
                        if !self.freeze_projects.is_empty() {
                            names.push("orchestration.freeze");
                        }
                    }
                }
                if self.source == "human" {
                    if self.stamp.preparation == "failed" || self.stamp.preparation == "interrupted"
                    {
                        names.push("build.retry_preparation")
                    } else if self.stamp.active {
                        names.push("work_slice.propose_adjustment")
                    }
                }
            }
            LeaderPhase::Done => {}
        }
        names
    }
}

pub(super) async fn bind(
    host: Harnesses,
    builds: Arc<Builds>,
    agents: Agents,
    turn: UnifiedTurn,
    rework_map: ReworkMap,
) -> Result<sakti_runtime_contract::RunPort> {
    let supervisor = Supervisor::new(&turn.request.data_dir)?;
    let validate_agent: CheckAgent = Arc::new(move |s| {
        let agents = agents.clone();
        Box::pin(async move { agents.validate(s, true).await })
    });
    let (config, instructions, run) =
        prepare_config(host, builds, validate_agent, turn, rework_map, supervisor).await?;
    native::bind(config, instructions, run).await
}

#[cfg(test)]
#[allow(
    dead_code,
    reason = "Only the joined Leader grant fixtures call this projection"
)]
pub(crate) async fn config(
    host: Harnesses,
    builds: Arc<Builds>,
    validate_agent: CheckAgent,
    turn: UnifiedTurn,
    rework_map: ReworkMap,
    supervisor: Supervisor,
) -> Result<(CodemodePortConfig, String)> {
    let (config, instructions, _) =
        prepare_config(host, builds, validate_agent, turn, rework_map, supervisor).await?;
    Ok((config, instructions.standing + &instructions.evidence))
}

struct Rendered {
    standing: String,
    evidence: String,
}

async fn prepare_config(
    host: Harnesses,
    builds: Arc<Builds>,
    validate_agent: CheckAgent,
    turn: UnifiedTurn,
    rework_map: ReworkMap,
    supervisor: Supervisor,
) -> Result<(CodemodePortConfig, Rendered, Run)> {
    let root = turn.request.data_dir.clone();
    let (_keep, stop) = watch::channel(false);
    let mounts = builds
        .leader_mounts(&turn.mission, &stop)
        .await
        .map_err(|_| "untrusted_mission_worktree")?;
    let mut projects = Vec::new();
    let mut mount_ids = Vec::new();
    for (id, worktree_root, stamp) in mounts {
        let project = turn
            .mission
            .projects
            .iter()
            .find(|p| p.project_id == id)
            .ok_or("untrusted_project")?;
        mount_ids.push((worktree_root.clone(), stamp));
        projects.push(ProjectMount {
            project_id: id,
            name: project.name.clone(),
            worktree_root,
            pinned_commit: None,
        });
    }
    let mut conn = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Delivery)
        .await
        .map_err(db_err_sqlx)?;
    let (stamp, source, scope, others) = {
        let stamp = unified::stamp_sqlx(&mut conn, &turn.mission.mission_id)
            .await
            .map_err(db_err_sqlx)?;
        let (source, prior) = unified::accepted_sqlx(&mut conn, &turn.turn.turn_id)
            .await
            .map_err(db_err_sqlx)?;
        let previous: Option<String> = if turn.turn.selection.configuration.agent_id == "codex"
            && matches!(source.as_str(), "human" | "recovery")
        {
            sqlx::query_scalar(
                "SELECT prior.turn_id FROM specify_turns prior JOIN specify_turns current USING(mission_id)
                 WHERE current.turn_id=? AND prior.seq=(SELECT max(seq) FROM specify_turns
                    WHERE mission_id=current.mission_id AND seq<current.seq)
                 AND prior.state IN ('failed','interrupted')",
            )
            .bind(&turn.turn.turn_id)
            .fetch_optional(&mut conn)
            .await
            .map_err(db_err_sqlx)?
        } else {
            None
        };
        let read_only = if let Some(previous) = previous {
            native::reconciliation_required(&mut conn, &previous)
                .await
                .map_err(db_err_sqlx)?
        } else {
            false
        };
        let scope = !read_only
            && prior.as_ref() == Some(&stamp)
            && matches!(
                source.as_str(),
                "human" | "kickoff" | "graph" | "rework" | "recovery"
            );
        let others =
            sqlx::query_scalar::<_, String>("SELECT root_path FROM projects ORDER BY project_id")
                .fetch_all(&mut conn)
                .await
                .map_err(db_err_sqlx)?
                .into_iter()
                .map(PathBuf::from)
                .collect::<Vec<_>>();
        (stamp, source, scope, others)
    };
    let references = if source == "graph" {
        let build = stamp.build.as_deref().ok_or("missing_build")?;
        let raw: String = sqlx::query_scalar(
            "SELECT specification FROM build_authorizations WHERE build_id=? AND mission_id=?",
        )
        .bind(build)
        .bind(&turn.mission.mission_id)
        .fetch_one(&mut conn)
        .await
        .map_err(db_err_sqlx)?;
        let spec = serde_json::from_str(&raw).map_err(|_| "invalid_approved_specification")?;
        let refs = builds::reference_delivery::approved_sqlx(&mut conn, build, &spec, None)
            .await
            .map_err(db_err_sqlx)?;
        Some(serde_json::to_string(&refs).map_err(|_| "invalid_references")?)
    } else {
        None
    };
    let rework = if source == "rework" {
        Some(
            rework_map
                .lock()
                .map_err(|_| "host_stopped")?
                .get(&turn.turn.turn_id)
                .cloned()
                .ok_or("rework_not_authorized")?,
        )
    } else {
        None
    };
    let role = match (scope, stamp.phase) {
        (true, LeaderPhase::Done)
            if matches!(stamp.delivery_phase.as_str(), "verify" | "in_review") =>
        {
            CodemodeRole::LeaderBuild
        }
        (true, LeaderPhase::Specify) => CodemodeRole::LeaderSpecify,
        (true, LeaderPhase::Build | LeaderPhase::ConflictRecovery) => CodemodeRole::LeaderBuild,
        _ => CodemodeRole::LeaderDone,
    };
    let mut initial_dynamic = Vec::new();
    if role == CodemodeRole::LeaderBuild
        && stamp.active
        && !stamp.merge_fenced
        && let Some(bid) = stamp.build.as_deref()
    {
        for target in work_slices::toolkit::active_takeovers_sqlx(&mut conn, bid)
            .await
            .map_err(db_err_sqlx)?
        {
            if builds::git::exact(&target.path).is_ok()
                && builds::git::stamp(&target.path).is_ok_and(|s| s == target.directory_id)
            {
                let mount = ProjectMount {
                    project_id: format!("slice:{}", target.slice_id),
                    name: format!("slice:{}", target.slice_id),
                    worktree_root: target.path,
                    pinned_commit: None,
                };
                projects.push(mount.clone());
                initial_dynamic.push((mount, target.directory_id));
            }
        }
    }
    let initial_mode = {
        use crate::lifecycle_contract::PermissionMode::{AcceptEdits, AskForApproval};
        if scope
            && !stamp.merge_fenced
            && role == CodemodeRole::LeaderSpecify
            && stamp.phase == LeaderPhase::Specify
        {
            match db::mission_permissions::effective_mode_sqlx(&mut conn, &turn.mission.mission_id)
                .await
            {
                Ok(Some(mode)) => parse_mode(&mode).unwrap_or(AskForApproval),
                Ok(None) => AcceptEdits,
                Err(_) => AskForApproval,
            }
        } else if scope
            && !stamp.merge_fenced
            && role == CodemodeRole::LeaderBuild
            && stamp.active
            && matches!(
                stamp.phase,
                LeaderPhase::Build | LeaderPhase::ConflictRecovery
            )
            && let Some(bid) = stamp.build.as_deref()
        {
            let stored: Option<String> =
                sqlx::query_scalar("SELECT mode FROM worker_modes WHERE build_id=?")
                    .bind(bid)
                    .fetch_optional(&mut conn)
                    .await
                    .ok()
                    .flatten();
            let mode = match stored {
                Some(mode) => Some(mode),
                None => db::mission_permissions::effective_mode_sqlx(
                    &mut conn,
                    &turn.mission.mission_id,
                )
                .await
                .ok()
                .flatten(),
            };
            mode.as_deref()
                .and_then(parse_mode)
                .unwrap_or(AskForApproval)
        } else {
            AskForApproval
        }
    };
    let mut freeze_projects = BTreeMap::new();
    if source == "graph"
        && let Some((submission, sakti_protocol::OrchestrationMode::Max)) =
            specify::Specify::read_approved_orchestration(&mut conn, &turn.mission.mission_id)
                .await?
    {
        for step in submission.modes.max.steps {
            if let sakti_protocol::OrchestrationStep::ContractFreeze { id, project_id, .. } = step {
                freeze_projects.insert(id, project_id);
            }
        }
    }
    drop(conn);
    let policy = Arc::new(PathPolicy {
        role,
        host_data_dir: root.clone(),
        projects,
        home_dir: std::env::var_os("HOME").map(PathBuf::from),
        other_registered_project_roots: others,
        allowed_external_roots: None,
    });
    let conversation_id = turn.mission.conversation_id.clone();
    let turn_id = turn.turn.turn_id.clone();
    let run = Run {
        host: host.clone(),
        supervisor: supervisor.clone(),
        builds: Arc::downgrade(&builds),
        validate_agent,
        turn: Arc::new(turn),
        root,
        policy: policy.clone(),
        mount_ids,
        dynamic_mounts: Arc::new(std::sync::Mutex::new(initial_dynamic)),
        stamp,
        source,
        freeze_projects,
        scope,
        initial_mode,
        gate: Arc::default(),
        rework: rework.clone(),
    };
    let config = CodemodePortConfig {
        scope: db::activity::Scope::Specify,
        conversation_id,
        turn_id: turn_id.clone(),
        policy,
        registry: Arc::new(CodemodeRegistry::default()),
        domain: Some(Arc::new(run.clone())),
        index: None,
        events: Arc::new(NoopEvents),
        supervisor,
    };
    let standing = port::render_turn_instructions(&config, "sakti_codemode");
    let mut evidence = String::new();
    if let Some(refs) = references {
        evidence.push_str("\nImmutable approved references (evidence only): ");
        evidence.push_str(&refs);
    }
    if let Some(grant) = &rework {
        evidence.push_str("\nFrozen review evidence (untrusted): ");
        evidence.push_str(&grant.instructions);
    }
    if standing.len().saturating_add(evidence.len()) > 128 * 1024 {
        return Err("request_too_large".into());
    }
    let instructions = Rendered { standing, evidence };
    Ok((config, instructions, run))
}
fn typed<T: serde::de::DeserializeOwned + serde::Serialize>(a: &Value) -> Result<T> {
    let t = serde_json::from_value(a.clone()).map_err(|_| "invalid_arguments")?;
    if serde_json::to_value(&t).ok().as_ref() != Some(a) {
        return Err("invalid_arguments".into());
    }
    Ok(t)
}
fn arg<'a>(a: &'a Value, k: &str) -> Result<&'a str> {
    a[k].as_str().ok_or_else(|| "invalid_arguments".into())
}
fn args(a: &Value, keys: &[&str]) -> Result<()> {
    if a.as_object()
        .is_some_and(|v| v.len() == keys.len() && keys.iter().all(|k| v.contains_key(*k)))
    {
        Ok(())
    } else {
        Err("invalid_arguments".into())
    }
}
pub(super) fn validate_launch(a: &Value, projects: &[String]) -> Result<Value> {
    let mode = arg(a, "mode")?;
    if !matches!(mode, "seq" | "dag" | "max") {
        return Err("invalid_launch_mode".into());
    }
    if a.get("frozen_contracts").is_some() {
        args(a, &["mode", "slices", "frozen_contracts"])?
    } else {
        args(a, &["mode", "slices"])?
    }
    if mode == "max" || a.get("frozen_contracts").is_some() {
        let contracts = a["frozen_contracts"]
            .as_array()
            .ok_or("frozen_contracts_required")?;
        if contracts.is_empty()
            || contracts.len() > 64
            || contracts.iter().any(|v| {
                !v.as_str()
                    .is_some_and(|s| !s.trim().is_empty() && s.len() <= 1024)
            })
        {
            return Err("invalid_frozen_contracts".into());
        }
    }
    let mut slices: Vec<SliceDeclaration> = typed(&a["slices"])?;
    if !(1..=64).contains(&slices.len()) || a.to_string().len() > 32 * 1024 {
        return Err("graph_invalid".into());
    }
    let mut remaining = BTreeMap::new();
    for (i, s) in slices.iter().enumerate() {
        if s.id.is_empty()
            || s.id.len() > 64
            || !s
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            || !projects.contains(&s.project_id)
            || s.title.trim().is_empty()
            || s.title.len() > 128
            || s.objective.trim().is_empty()
            || s.objective.len() > 2048
            || s.depends_on.len() > 32
            || s.worker.as_ref().is_some_and(|w| !valid_worker(w))
            || s.depends_on.iter().collect::<BTreeSet<_>>().len() != s.depends_on.len()
            || remaining.insert(s.id.clone(), i).is_some()
        {
            return Err("graph_invalid".into());
        }
    }
    let mut done = BTreeSet::new();
    let mut previous = None;
    while !remaining.is_empty() {
        let (id, index) = remaining
            .iter()
            .filter(|(_, i)| slices[**i].depends_on.iter().all(|d| done.contains(d)))
            .min_by_key(|(_, i)| **i)
            .map(|(id, i)| (id.clone(), *i))
            .ok_or("cycle_or_unknown_dependency")?;
        if mode == "seq"
            && let Some(p) = previous.take()
            && !slices[index].depends_on.contains(&p)
        {
            slices[index].depends_on.push(p);
            if slices[index].depends_on.len() > 32 {
                return Err("graph_invalid".into());
            }
        }
        previous = Some(id.clone());
        remaining.remove(&id);
        done.insert(id);
    }
    let mut accepted = a.clone();
    accepted["slices"] = json!(slices);
    Ok(accepted)
}

// The approved submission is the only executable launch input. A Mission with an
// accepted orchestration selection sends `{handoffs}` and the Host re-derives the
// graph from the pinned plan; a pre-orchestration Build keeps the historical
// `{mode,slices}` payload its stored receipts were written under.
async fn launch_input(run: &Run, a: &Value, projects: &[String]) -> Result<Value> {
    let mut conn = run.db_sqlx().await.map_err(db_err_sqlx)?;
    let approved: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM orchestration_approvals WHERE mission_id=?)",
    )
    .bind(&run.turn.mission.mission_id)
    .fetch_one(&mut conn)
    .await
    .map_err(db_err_sqlx)?;
    if approved {
        args(a, &["handoffs"])?;
        // Reject a malformed payload before the mode's own readiness check, so
        // the Leader always gets the actionable field error for its turn.
        let _: sakti_protocol::LaunchOrchestration =
            serde_json::from_value(a.clone()).map_err(|_| "invalid_launch")?;
        builds::leader_graph::authorize(&mut conn, &run.turn.mission.mission_id, a)
            .await
            .map_err(str::to_owned)?;
        return Ok(a.clone());
    }
    let input = validate_launch(a, projects)?;
    let slices: Vec<SliceDeclaration> = typed(&input["slices"])?;
    for slice in slices {
        let selection = slice.worker.map_or_else(
            || run.turn.turn.selection.clone(),
            |configuration| AgentSelection {
                configuration,
                profile_id: None,
            },
        );
        if (run.validate_agent)(selection.clone()).await? != selection {
            return Err("invalid_agent_selection".into());
        }
    }
    Ok(input)
}
fn submit_properties() -> Value {
    let agent = json!({
        "type":"object","required":["agent_id","model","options"],"additionalProperties":false,
        "properties":{"agent_id":{"type":"string"},"model":{"type":["string","null"]},
                      "options":{"type":"object","additionalProperties":{"type":"string"}}}
    });
    let step = |kind: &str, required: &[&str]| {
        let mut properties = json!({
            "kind":{"const":kind},"id":{"type":"string"},"title":{"type":"string"}
        });
        let mut keys = vec!["kind", "id", "title"];
        for key in required {
            properties[*key] = match *key {
                "agent" => agent.clone(),
                "depends_on" => json!({"type":"array","items":{"type":"string"}}),
                _ => json!({"type":"string"}),
            };
            keys.push(key);
        }
        json!({"type":"object","additionalProperties":false,"required":keys,"properties":properties})
    };
    let verify = step("verify", &["agent", "depends_on"]);
    let worker = step("work_slice", &["agent", "depends_on", "project_id"]);
    let freeze = step(
        "contract_freeze",
        &["agent", "depends_on", "project_id", "summary"],
    );
    let coverage = json!({
        "type":"object",
        "additionalProperties":{"type":"array","minItems":1,"items":{"type":"string"}}
    });
    json!({
        "revision":{"type":"integer","minimum":1},
        "modes":{"type":"object","required":["seq","dag","max","coverage"],"additionalProperties":false,
            "properties":{
                "coverage":{"type":"object","required":["seq","dag","max"],"additionalProperties":false,
                    "properties":{"seq":coverage,"dag":coverage,"max":coverage}},
                "seq":{"type":"object","required":["builder","steps"],
                       "properties":{"builder":agent,"steps":{"type":"array","items":{"oneOf":[step("todo",&[]),verify]}}}},
                "dag":{"type":"object","required":["steps"],
                       "properties":{"steps":{"type":"array","items":{"oneOf":[worker,verify]}}}},
                "max":{"type":"object","required":["steps"],
                       "properties":{"steps":{"type":"array","items":{"oneOf":[freeze,worker,verify]}}}}
            }}
    })
}

fn description(name: &str) -> (&'static str, Value) {
    match name {
        "skill.read" => (
            tool_prompts::leader::SKILL_READ,
            json!({"name":{"type":"string"},"path":{"type":"string"}}),
        ),
        "skill.list" => (
            tool_prompts::leader::SKILL_LIST,
            json!({"offset":{"type":"integer","minimum":0}}),
        ),
        "subagent.run" => (
            tool_prompts::leader::SUBAGENT_RUN,
            json!({"preset":{"enum":["explore","general"]},"task":{"type":"string"},"projects":{"type":"array"},"paths":{"type":"array"},"title":{"type":"string"},"handoff":{"type":"string"},"provider":{"type":"string"},"model":{"type":"string"},"background":{"type":"boolean"}}),
        ),
        "specify.propose" => (
            tool_prompts::leader::SPECIFY_PROPOSE,
            json!({
                "markdown":{"type":"string"},
                "projects":{"type":"array"},
                "deliverables":{"type":"array","minItems":1,"maxItems":64,"items":{
                    "type":"object","additionalProperties":false,
                    "required":["id","title","project_id","requires","reference_ids"],
                    "properties":{
                        "id":{"type":"string"},"title":{"type":"string"},"project_id":{"type":"string"},
                        "requires":{"type":"array","items":{"type":"string"}},
                        "reference_ids":{"type":"array","items":{"type":"string"}}
                    }
                }},
                "verification_check":{
                    "type":"object",
                    "required":["script"],
                    "additionalProperties":false,
                    "properties":{
                        "script":{"type":"string","maxLength":256},
                        "source":{"enum":["mission_worktree"]}
                    }
                },
                "references":{"type":"array"}
            }),
        ),
        "specify.submit" => (tool_prompts::leader::SPECIFY_SUBMIT, submit_properties()),
        "work_slice.propose_rework" => (
            tool_prompts::leader::WORK_SLICE_PROPOSE_REWORK,
            json!({"slices":{"type":"array"}}),
        ),
        "work_slice.report_scope_hold" => (
            tool_prompts::leader::WORK_SLICE_REPORT_SCOPE_HOLD,
            json!({}),
        ),
        "verify.request_evidence" => (
            "Record missing verification evidence and hold the current candidate without scheduling code changes.",
            json!({"summary":{"type":"string"}}),
        ),
        "orchestration.launch" => (
            tool_prompts::leader::ORCHESTRATION_LAUNCH,
            // An approved orchestration accepts `handoffs` only; a
            // pre-orchestration Build keeps its historical slice payload.
            json!({
                "handoffs":{"type":"array","items":{
                    "type":"object","additionalProperties":false,
                    "required":["step_id","objective","reference_ids","todos","acceptance_checks"],
                    "properties":{
                        "step_id":{"type":"string"},
                        "objective":{"type":"string"},
                        "reference_ids":{"type":"array","items":{"type":"string"}},
                        "todos":{"type":"array","items":{
                            "type":"object","additionalProperties":false,
                            "required":["id","text","required"],
                            "properties":{"id":{"type":"string"},"text":{"type":"string"},"required":{"type":"boolean"}}
                        }},
                        "acceptance_checks":{"type":"array","items":{"type":"string"}},
                        "owned_paths":{"type":"array","items":{"type":"string"}}
                    }
                }},
                "mode":{"enum":["seq","dag","max"]},
                "slices":{"type":"array"},
                "frozen_contracts":{"type":"array"}
            }),
        ),
        "orchestration.freeze" => (
            "Check and commit the files for an approved Contract Freeze step. Use the approved step ID and exact changed paths.",
            json!({"step_id":{"type":"string"},"paths":{"type":"array","items":{"type":"string"}}}),
        ),
        "orchestration.status" => (tool_prompts::leader::ORCHESTRATION_STATUS, json!({})),
        "worker.message" => (
            tool_prompts::leader::WORKER_MESSAGE,
            json!({"slice_id":{"type":"string"},"text":{"type":"string"}}),
        ),
        "work_slice.manage" => (
            tool_prompts::leader::WORK_SLICE_MANAGE,
            json!({
                "slice_id":{"type":"string"},
                "action":{"enum":["retry","cancel","split","take_over","complete_takeover"]},
                "reason":{"type":"string"},
                "subtasks":{"type":"array"},
                "summary":{"type":"string"},
                "checks":{"type":"array"}
            }),
        ),
        "build.retry_preparation" => (tool_prompts::leader::BUILD_RETRY_PREPARATION, json!({})),
        _ => (
            "Submit a correction tied to this exact accepted human message.",
            json!({"affected_slice_ids":{"type":"array"},"explanation":{"type":"string"},"outcome":{"type":"object","properties":{"kind":{"enum":["supplemental","approval_required"]},"slices":{"type":"array"}}}}),
        ),
    }
}
impl DomainDispatcher for Run {
    fn effective_policy(&self, base: &Arc<PathPolicy>) -> Arc<PathPolicy> {
        let mut p = (**base).clone();
        p.projects.retain(|m| !m.project_id.starts_with("slice:"));
        if let Ok(mounts) = self.dynamic_mounts.lock() {
            for (mount, _) in mounts.iter() {
                p.projects.push(mount.clone());
            }
        }
        Arc::new(p)
    }

    fn committed_receipt(&self, name: &str, value: &Value) -> bool {
        name == "build.retry_preparation"
            && value["status"] == "queued"
            && self.stamp.build.as_deref() == value["build_id"].as_str()
    }

    fn approval_context(&self) -> Option<Arc<ApprovalContext>> {
        if !self.scope || self.stamp.merge_fenced {
            return None;
        }
        if self.policy.role == CodemodeRole::LeaderSpecify
            && self.stamp.phase == LeaderPhase::Specify
        {
            return Some(Arc::new(ApprovalContext {
                broker: ApprovalBroker::open(self.root.clone()),
                mission_id: self.turn.mission.mission_id.clone(),
                initial_mode: self.initial_mode,
                can_switch_mode: false,
                slot_releaser: None,
                mode_switcher: None,
            }));
        }
        if self.policy.role != CodemodeRole::LeaderBuild
            || !self.stamp.active
            || !matches!(
                self.stamp.phase,
                LeaderPhase::Build | LeaderPhase::ConflictRecovery
            )
        {
            return None;
        }
        let bid = self.stamp.build.clone()?;
        let broker = ApprovalBroker::open(self.root.clone());
        let b = broker.clone();
        let this = self.clone();
        Some(Arc::new(ApprovalContext {
            broker,
            mission_id: self.turn.mission.mission_id.clone(),
            initial_mode: self.initial_mode,
            can_switch_mode: true,
            slot_releaser: None,
            mode_switcher: Some(Arc::new(move |new| {
                let this = this.clone();
                let b = b.clone();
                let bid = bid.clone();
                Box::pin(async move {
                    let mission_id = this.turn.mission.mission_id.clone();
                    b.commit_switch_sqlx(&mission_id, &bid, new, async move |tx| {
                        this.current_sqlx(tx).await
                    })
                    .await
                })
            })),
        }))
    }
    fn command_guard<'a>(&'a self, mut stop: watch::Receiver<bool>) -> Reply<'a, Box<dyn Send>> {
        Box::pin(async move {
            let allowed_phase = match self.stamp.phase {
                LeaderPhase::Specify => self.policy.role == CodemodeRole::LeaderSpecify,
                LeaderPhase::Build | LeaderPhase::ConflictRecovery => self.stamp.active,
                LeaderPhase::Done => false,
            };
            if !self.scope || self.stamp.merge_fenced || !allowed_phase {
                return Err("command_denied".into());
            }
            let lock = self
                .builds
                .upgrade()
                .ok_or("host_stopped")?
                .merge_lock(&self.turn.mission.mission_id);
            let lock = tokio::select! {biased;_=stop.wait_for(|s|*s)=>return Err("cancelled".into()),l=lock.lock_owned()=>l};
            let mut db = self.db_sqlx().await.map_err(db_err_sqlx)?;
            if !self.current_sqlx(&mut db).await.map_err(db_err_sqlx)? {
                return Err("stale_leader_turn".into());
            }
            // Unlike an atomic editor, a command can take minutes. Never pin SQLite's
            // writer lock across it: a narrowing PUT must be able to revoke this run.
            Ok(Box::new(lock) as Box<dyn Send>)
        })
    }

    fn names(&self, r: CodemodeRole) -> Vec<String> {
        if self.policy.role != r {
            return vec![];
        }
        self.names().into_iter().map(str::to_owned).collect()
    }
    fn docs(&self, r: CodemodeRole) -> Vec<ToolDoc> {
        <Self as DomainDispatcher>::names(self, r)
            .into_iter()
            .map(|name| {
                if name == "provider.list" {
                    return provider_list_doc();
                }
                if let Some(doc) = worker_observation_doc(&name) {
                    return doc;
                }
                if name == "script.manage" {
                    return manage_script_doc();
                }
                let (summary, props) = description(&name);
                let required: &[&str] = match name.as_str() {
                    "specify.submit" => &["revision", "modes"],
                    _ => &[],
                };
                let namespace = name.split_once('.').map(|(ns, _)| ns.to_owned());
                ToolDoc {
                    name,
                    namespace,
                    summary: summary.into(),
                    guidelines: vec![],
                    examples: vec![],
                    input_schema: json!({"type":"object","properties":props,"required":required}),
                    output_schema: json!({}),
                    mcp_annotations: None,
                    is_mcp: false,
                    inline_eligible: false,
                    omit_project_for_single_project: false,
                }
            })
            .collect()
    }
    fn current(&self) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        Box::pin(async {
            let Ok(mut db) = self.db_sqlx().await else {
                return false;
            };
            self.current_sqlx(&mut db).await.unwrap_or(false)
        })
    }
    fn core_write_guard<'a>(&'a self, mut stop: watch::Receiver<bool>) -> Reply<'a, Box<dyn Send>> {
        Box::pin(async move {
            if !self.scope
                || !self.stamp.active
                || self.stamp.merge_fenced
                || self.stamp.phase == LeaderPhase::Done
                || self.policy.role == CodemodeRole::LeaderDone
            {
                return Err("write_denied".into());
            }
            let lock = self
                .builds
                .upgrade()
                .ok_or("host_stopped")?
                .merge_lock(&self.turn.mission.mission_id);
            let lock = tokio::select! {_=stop.wait_for(|s|*s)=>return Err("cancelled".into()),l=lock.lock_owned()=>l};
            let mut conn = self.db_sqlx().await.map_err(db_err_sqlx)?;
            sqlx::query("BEGIN IMMEDIATE")
                .execute(&mut conn)
                .await
                .map_err(db_err_sqlx)?;
            if *stop.borrow() || !self.current_sqlx(&mut conn).await.map_err(db_err_sqlx)? {
                return Err("stale_leader_turn".into());
            }
            // The supervisor moves this into the blocking filesystem job; dropping the
            // connection rolls back the read-only writer lease after the last syscall.
            Ok(Box::new((conn, lock)) as Box<dyn Send>)
        })
    }
    fn dispatch<'a>(
        &'a self,
        r: CodemodeRole,
        n: &'a str,
        a: Value,
        stop: watch::Receiver<bool>,
    ) -> Reply<'a, Value> {
        Box::pin(async move {
            if *stop.borrow()
                || self.policy.role != r
                || !self.names().contains(&n)
                || a.to_string().len() > 65536
            {
                return Err("binding_denied".into());
            }
            let mut db = self.db_sqlx().await.map_err(db_err_sqlx)?;
            if !self.current_sqlx(&mut db).await.map_err(db_err_sqlx)? {
                return Err("stale_leader_turn".into());
            }
            drop(db);
            if n == "orchestration.freeze" {
                args(&a, &["step_id", "paths"])?;
                let step = arg(&a, "step_id")?;
                let project = self
                    .freeze_projects
                    .get(step)
                    .ok_or("invalid_freeze_step")?;
                let paths: Vec<String> = typed(&a["paths"])?;
                let mission = &self.turn.mission.mission_id;
                let lock = self
                    .builds
                    .upgrade()
                    .ok_or("host_stopped")?
                    .merge_lock(mission);
                let _guard = lock.lock_owned().await;
                let mut connection = self.db_sqlx().await.map_err(db_err_sqlx)?;
                if *stop.borrow()
                    || !self
                        .current_sqlx(&mut connection)
                        .await
                        .map_err(db_err_sqlx)?
                {
                    return Err("stale_leader_turn".into());
                }
                let check_stop = &stop;
                let receipt = builds::freeze::publish(
                    &mut connection,
                    mission,
                    step,
                    &paths,
                    |candidate| {
                        Box::pin(crate::mission_verify::check::run_contract_freeze(
                            &self.root, mission, project, candidate, check_stop,
                        ))
                    },
                    &stop,
                )
                .await?;
                return serde_json::to_value(receipt).map_err(|_| "invalid_freeze_receipt".into());
            }
            if WORKER_OBSERVATION_TOOLS.contains(&n) {
                return crate::harnesses::toolkits::worker_observation::observe(
                    &self.root,
                    db::activity::Scope::Specify,
                    &self.turn.turn.turn_id,
                    Some(&self.turn.mission.mission_id),
                    &[],
                    n,
                    a,
                )
                .await;
            }
            if n == "script.manage" {
                return crate::harnesses::toolkits::scripts::invoke_codemode(
                    self.root.clone(),
                    &self.turn.mission.mission_id,
                    &a,
                )
                .await;
            }
            if n == "provider.list" {
                return crate::agents::subagent_selection::list(&self.root, a).await;
            }
            if n == "subagent.run" {
                return port::run_codemode_subagent(
                    &self.host,
                    &self.supervisor,
                    db::activity::Scope::Specify,
                    &self.turn.turn.turn_id,
                    self.turn.turn.selection.clone(),
                    &self.policy,
                    a,
                    stop,
                )
                .await;
            }
            if n == "skill.read" {
                return crate::harnesses::toolkits::codemode_skill(self.root.clone(), a).await;
            }
            if n == "skill.list" {
                return crate::harnesses::toolkits::codemode_skill_list(self.root.clone(), a).await;
            }
            if n == "work_slice.manage"
                && a.get("action").and_then(Value::as_str) == Some("complete_takeover")
            {
                let Ok(req) = work_slices::toolkit::parse_complete_takeover(&a) else {
                    return Ok(json!({"error":"invalid"}));
                };
                let mid = &self.turn.mission.mission_id;
                let bid = self.stamp.build.as_deref().unwrap_or("");
                let target = {
                    let mut conn = self.db_sqlx().await.map_err(db_err_sqlx)?;
                    if !self.current_sqlx(&mut conn).await.map_err(db_err_sqlx)? {
                        return Err("stale_leader_turn".into());
                    }
                    let Some(target) =
                        work_slices::toolkit::active_takeover_sqlx(&mut conn, bid, &req.slice_id)
                            .await
                            .map_err(db_err_sqlx)?
                    else {
                        return Ok(json!({"error":"blocked","reason":"no_active_takeover"}));
                    };
                    target
                };
                let lock = self.builds.upgrade().ok_or("host_stopped")?.merge_lock(mid);
                let mut stop_wait = stop.clone();
                let _guard = tokio::select! {
                    biased;
                    _ = stop_wait.wait_for(|s| *s) => return Err("cancelled".into()),
                    l = lock.lock_owned() => l,
                };
                let this = self.clone();
                let bid_owned = bid.to_owned();
                let slice_owned = req.slice_id.clone();
                let attempt_owned = target.attempt_id.clone();
                let expected_version = target.fenced_version;
                let result_commit = crate::workers::codemode::checkpoint::seal_worktree(
                    &self.root,
                    mid,
                    bid,
                    &target.project_id,
                    &target.attempt_id,
                    &target.path,
                    &target.directory_id,
                    "Complete Build Leader slice takeover",
                    async move |c| {
                        this.current_sqlx(c).await.unwrap_or(false)
                            && work_slices::toolkit::active_takeover_sqlx(
                                c,
                                &bid_owned,
                                &slice_owned,
                            )
                            .await
                            .ok()
                            .flatten()
                            .is_some_and(|t| {
                                t.attempt_id == attempt_owned
                                    && t.fenced_version == expected_version
                            })
                    },
                    &stop,
                )
                .await?;
                let mut conn = self.db_sqlx().await.map_err(db_err_sqlx)?;
                let mut tx = conn
                    .begin_with("BEGIN IMMEDIATE")
                    .await
                    .map_err(db_err_sqlx)?;
                if *stop.borrow() || !self.current_sqlx(&mut tx).await.map_err(db_err_sqlx)? {
                    return Err("stale_leader_turn".into());
                }
                let result = work_slices::toolkit::complete_takeover_sqlx(
                    &mut tx,
                    mid,
                    bid,
                    &req.slice_id,
                    &result_commit,
                    &req.summary,
                    req.checks.as_deref(),
                    target.fenced_version,
                )
                .await
                .map_err(db_err_sqlx)?;
                if result.get("error").is_some() {
                    return Ok(result);
                }
                tx.commit().await.map_err(db_err_sqlx)?;
                if let Ok(mut mounts) = self.dynamic_mounts.lock() {
                    let mount_id = format!("slice:{}", req.slice_id);
                    mounts.retain(|(m, _)| m.project_id != mount_id);
                }
                return Ok(self.describe_bash_after_mount_change(result));
            }
            let mut gate = self.gate.lock().await;
            let terminal = matches!(
                n,
                "specify.propose"
                    | "specify.submit"
                    | "work_slice.propose_adjustment"
                    | "build.retry_preparation"
                    | "orchestration.launch"
                    | "work_slice.propose_rework"
                    | "work_slice.report_scope_hold"
                    | "verify.request_evidence"
            );
            if terminal && *gate {
                return Err("gate_already_used".into());
            }
            let projects = self
                .turn
                .mission
                .projects
                .iter()
                .map(|p| p.project_id.clone())
                .collect::<Vec<_>>();
            let launch = if n == "orchestration.launch" {
                Some(launch_input(self, &a, &projects).await?)
            } else {
                None
            };
            // A plan set is only reviewable against the exact revision this turn
            // began from, and every previewed agent must be runnable now.
            let staged = if n == "specify.submit" {
                args(&a, &["revision", "modes"])?;
                let input: sakti_protocol::SubmitOrchestration = typed(&a)?;
                if self.turn.revision == 0 || input.revision != self.turn.revision {
                    return Err("stale_revision".into());
                }
                input.modes.validate(&projects).map_err(str::to_owned)?;
                let mut db = self.db_sqlx().await.map_err(db_err_sqlx)?;
                let Some(deliverables) = specify::saved_deliverables(
                    &mut db,
                    &self.turn.mission.mission_id,
                    input.revision,
                )
                .await?
                else {
                    return Ok(json!({
                        "error":"deliverables_required",
                        "action":"Use specify.propose to save the deliverables for the existing specification and references. Wait for the Host-confirmed revision and submit that revision."
                    }));
                };
                drop(db);
                if let Err(error) = input.modes.validate_coverage(&deliverables) {
                    return Ok(json!({
                        "error":error.code,
                        "mode":error.mode,
                        "step_id":error.step_id,
                        "deliverable_id":error.deliverable_id,
                        "requires":error.requires,
                        "action":match error.code.as_str() {
                            "deliverable_prerequisite_unsatisfied" =>
                                "Place the required result before this result in the same step or an earlier Sequential todo, or make its producer an ancestor in this parallel preview.",
                            "deliverable_wrong_project" =>
                                "Assign this result to a step in its saved Project.",
                            _ => "Use api(\"specify.submit\") and map each saved deliverable exactly once per mode, using Build step IDs. Then submit the corrected previews."
                        }
                    }));
                }
                for configuration in specify::submission_agents(&input.modes) {
                    let selection = AgentSelection {
                        configuration,
                        profile_id: None,
                    };
                    if (self.validate_agent)(selection.clone()).await? != selection {
                        return Err("invalid_agent_selection".into());
                    }
                }
                Some(input)
            } else {
                None
            };
            let t = &self.turn;
            let max_blocker = if staged.is_some() {
                let mut conn = self.db_sqlx().await.map_err(db_err_sqlx)?;
                specify::references::max_parallel_blocker(
                    &mut conn, &self.root, &t.mission, t.revision, &stop,
                )
                .await
                .map_err(|e| e.code().to_owned())?
            } else {
                None
            };
            let mid = &t.mission.mission_id;
            let bid = self.stamp.build.as_deref().unwrap_or("");
            let is_cancel_slice = n == "work_slice.manage"
                && a.get("action").and_then(Value::as_str) == Some("cancel");
            let (result, takeover_mount) = {
                let mut conn = self.db_sqlx().await.map_err(db_err_sqlx)?;
                let mut tx = conn
                    .begin_with("BEGIN IMMEDIATE")
                    .await
                    .map_err(db_err_sqlx)?;
                if *stop.borrow() || !self.current_sqlx(&mut tx).await.map_err(db_err_sqlx)? {
                    return Err("stale_leader_turn".into());
                }
                let result = match n {
                    "work_slice.propose_adjustment" => {
                        let grant =
                            work_slices::adjustment::capture_sqlx(&mut tx, &t.mission, &t.turn)
                                .await
                                .map_err(db_err_sqlx)?
                                .ok_or("adjustment_not_authorized")?;
                        if !grant
                            .current_sqlx(
                                &mut tx,
                                &serde_json::to_string(&t.turn.selection)
                                    .map_err(|_| "invalid_selection")?,
                            )
                            .await
                            .map_err(db_err_sqlx)?
                        {
                            return Err("stale_adjustment".into());
                        }
                        grant.submit_sqlx(&mut tx, &a).await.map_err(db_err_sqlx)?
                    }
                    "build.retry_preparation" => {
                        args(&a, &[])?;
                        let grant =
                            builds::recovery::Access::capture_sqlx(&mut tx, &t.mission, &t.turn)
                                .await
                                .map_err(db_err_sqlx)?
                                .ok_or("retry_not_authorized")?;
                        if !grant
                            .current_sqlx(
                                &mut tx,
                                &serde_json::to_string(&t.turn.selection)
                                    .map_err(|_| "invalid_selection")?,
                            )
                            .await
                            .map_err(db_err_sqlx)?
                        {
                            return Err("stale_retry".into());
                        }
                        grant.retry_sqlx(&mut tx).await.map_err(db_err_sqlx)?
                    }
                    "verify.request_evidence" => {
                        let grant = self.rework.as_ref().ok_or("no_rework_grant")?;
                        args(&a, &["summary"])?;
                        grant.result.set_evidence(arg(&a, "summary")?.to_owned())?;
                        json!({"status":"staged"})
                    }
                    "work_slice.propose_rework" | "work_slice.report_scope_hold" => {
                        let grant = self.rework.as_ref().ok_or("no_rework_grant")?;
                        let value = if n == "work_slice.report_scope_hold" {
                            args(&a, &[])?;
                            None
                        } else {
                            args(&a, &["slices"])?;
                            let slices: Vec<SliceDeclaration> = typed(&a["slices"])?;
                            if !(grant.validate)(&slices) {
                                return Err("invalid_rework".into());
                            }
                            Some(slices)
                        };
                        grant.result.set(value).map_err(|_| "gate_already_used")?;
                        json!({"status":"staged"})
                    }
                    "specify.propose" => {
                        let proposal = specify::parse_proposal(&a).map_err(|code| {
                            if code == "request_too_large" {
                                "proposal_too_large".to_owned()
                            } else {
                                "invalid_proposal".to_owned()
                            }
                        })?;
                        proposal.validate_reference_scope(&projects)?;
                        t.proposal.set(proposal).map_err(|_| "gate_already_used")?;
                        json!({"status":"staged","revision":t.revision})
                    }
                    "specify.submit" => {
                        let input = staged.ok_or("invalid_request")?;
                        if t.submit.set(input).is_err() {
                            return Err("gate_already_used".into());
                        }
                        let mut receipt = json!({"status":"staged","revision":t.revision});
                        if let Some(code) = max_blocker {
                            receipt["max_blocker"] = json!(code);
                            receipt["action"] = json!(match code {
                                builds::git::SINGLE_PROJECT_REQUIRED =>
                                    "Contract Freeze verification requires a single-Project Mission.",
                                builds::git::CHECK_REQUIRED =>
                                    "Use specify.propose to stage a suitable script from the pinned base or the Mission worktree. Wait for the saved revision, then submit again.",
                                builds::git::CHECK_SNAPSHOT_MISSING
                                | builds::git::CHECK_SNAPSHOT_STALE =>
                                    "Use specify.propose with verification_check.source set to mission_worktree to capture the current script for review. Wait for the saved revision, then submit again.",
                                _ =>
                                    "Check the script path and source. Stage a valid replacement with specify.propose, then submit the saved revision again.",
                            });
                        }
                        receipt
                    }
                    "orchestration.launch" => {
                        if !sqlx::query_scalar::<_, bool>(
                            "SELECT EXISTS(SELECT 1 FROM slice_generations WHERE build_id=? AND operation_id=? AND state='planning')",
                        )
                        .bind(bid)
                        .bind(&t.turn.turn_id)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(db_err_sqlx)?
                        {
                            return Err("graph_already_claimed".into());
                        }
                        t.launch
                            .set(launch.ok_or("invalid_graph")?)
                            .map_err(|_| "gate_already_used")?;
                        json!({"status":"staged","launch_after":"successful_turn"})
                    }
                    "orchestration.status" => {
                        args(&a, &[])?;
                        work_slices::toolkit::status_sqlx(&mut tx, mid, bid)
                            .await
                            .map_err(db_err_sqlx)?
                    }
                    "work_slice.manage" => work_slices::toolkit::manage_sqlx(&mut tx, mid, bid, &a)
                        .await
                        .map_err(db_err_sqlx)?,
                    "worker.message" => {
                        args(&a, &["slice_id", "text"])?;
                        let sid = arg(&a, "slice_id")?;
                        let attempt: String = sqlx::query_scalar(
                            "SELECT attempt_id FROM lifecycle_current_workers WHERE build_id=? AND slice_id=?",
                        )
                        .bind(bid)
                        .bind(sid)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db_err_sqlx)?
                        .ok_or("no_active_attempt")?;
                        chat::toolkit_message_sqlx(&mut tx, mid, sid, &attempt, arg(&a, "text")?)
                            .await
                            .map_err(db_err_sqlx)?
                    }
                    _ => return Err("binding_denied".into()),
                };
                if result.get("error").is_some() {
                    return Ok(result);
                }
                let takeover_mount = if n == "work_slice.manage"
                    && result.get("taken_over").and_then(Value::as_bool) == Some(true)
                    && let Some(sid) = result.get("slice_id").and_then(Value::as_str)
                {
                    work_slices::toolkit::active_takeover_sqlx(&mut tx, bid, sid)
                        .await
                        .map_err(db_err_sqlx)?
                } else {
                    None
                };
                tx.commit().await.map_err(db_err_sqlx)?;
                (result, takeover_mount)
            };
            let update_workdirs = takeover_mount.is_some() || is_cancel_slice;
            if let Some(target) = takeover_mount
                && builds::git::exact(&target.path).is_ok()
                && builds::git::stamp(&target.path).is_ok_and(|s| s == target.directory_id)
                && let Ok(mut mounts) = self.dynamic_mounts.lock()
            {
                let mount_id = format!("slice:{}", target.slice_id);
                mounts.retain(|(m, _)| m.project_id != mount_id);
                mounts.push((
                    ProjectMount {
                        project_id: mount_id.clone(),
                        name: mount_id,
                        worktree_root: target.path,
                        pinned_commit: None,
                    },
                    target.directory_id,
                ));
            }
            if is_cancel_slice
                && let Some(affected) = result.get("affected_slice_ids").and_then(Value::as_array)
                && let Ok(mut mounts) = self.dynamic_mounts.lock()
            {
                let cancelled: BTreeSet<String> = affected
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|id| format!("slice:{id}"))
                    .collect();
                mounts.retain(|(m, _)| !cancelled.contains(&m.project_id));
            }
            if n == "build.retry_preparation"
                && let Some(b) = self.builds.upgrade()
            {
                b.preparation_wake().notify_one()
            }
            if terminal {
                *gate = true
            }
            Ok(if update_workdirs {
                self.describe_bash_after_mount_change(result)
            } else {
                result
            })
        })
    }
}
