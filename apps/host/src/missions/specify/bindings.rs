//! Joined Host adapter: provider receives one capability, never paths, commands,
//! alternate credentials, or free-form lifecycle authority.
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
                catalog::manage_script_doc,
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
use rusqlite::{Connection, OptionalExtension, params};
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
fn db_err(_: rusqlite::Error) -> String {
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
    stamp: Stamp,
    source: String,
    scope: bool,
    gate: Arc<tokio::sync::Mutex<bool>>,
    rework: Option<Arc<Rework>>,
}
impl Run {
    fn current(&self, c: &Connection) -> rusqlite::Result<bool> {
        let t = &self.turn;
        let live:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM specify_turns t JOIN mission_approvals a USING(mission_id)
          WHERE t.turn_id=? AND t.mission_id=? AND a.conversation_id=? AND t.state='running' AND t.cancel_requested=0 AND t.selection=?)",
          params![t.turn.turn_id,t.mission.mission_id,t.mission.conversation_id,serde_json::to_string(&t.turn.selection).map_err(|_|rusqlite::Error::InvalidQuery)?],|r|r.get(0))?;
        if self.source=="graph" && !c.query_row("SELECT EXISTS(SELECT 1 FROM slice_generations WHERE build_id=? AND operation_id=? AND state='planning')",params![self.stamp.build,self.turn.turn.turn_id],|r|r.get::<_,bool>(0))?{return Ok(false)}
        if let Some(grant) = &self.rework
            && !grant.current(
                c,
                &t.turn.turn_id,
                &serde_json::to_string(&t.turn.selection)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?,
            )?
        {
            return Ok(false);
        }
        Ok(live
            && unified::stamp(c, &t.mission.mission_id)? == self.stamp
            && self.mount_ids.iter().all(|(p, id)| {
                builds::git::exact(p).is_ok() && builds::git::stamp(p).is_ok_and(|s| s == *id)
            }))
    }
    fn db(&self) -> rusqlite::Result<Connection> {
        db::open(self.root.join("host.sqlite3"), db::Policy::Delivery)
    }
    fn names(&self) -> Vec<&'static str> {
        let mut names = vec!["read_skill"];
        if !self.scope {
            return names;
        }
        if self.stamp.merge_fenced {
            return names;
        }
        if self.rework.is_some() {
            return vec!["read_skill", "propose_rework_slices", "report_scope_hold"];
        }
        if matches!(self.stamp.delivery_phase.as_str(), "verify" | "in_review")
            && self.source == "human"
        {
            return vec!["read_skill", "propose_leader_adjustment"];
        }
        match self.stamp.phase {
            LeaderPhase::Specify => {
                names.extend(["propose_references", "propose_specification", "subagent"]);
                if self.stamp.revision > 0 {
                    names.push("request_build_approval")
                }
            }
            LeaderPhase::Build | LeaderPhase::ConflictRecovery => {
                if self.stamp.active {
                    names.extend([
                        "subagent",
                        "manage_script",
                        "orchestration_status",
                        "message_worker",
                        "manage_work_slice",
                    ]);
                    if self.source == "graph" {
                        names.push("launch_workers")
                    }
                }
                if self.source == "human" {
                    if self.stamp.preparation == "failed" || self.stamp.preparation == "interrupted"
                    {
                        names.push("retry_build_preparation")
                    } else if self.stamp.active {
                        names.push("propose_leader_adjustment")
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
    let selection = turn.turn.selection.clone();
    let turn_id = turn.turn.turn_id.clone();
    let validate_agent: CheckAgent = Arc::new(move |s| {
        let agents = agents.clone();
        Box::pin(async move { agents.validate(s, true).await })
    });
    let (config, instructions) = config(
        host.clone(),
        builds,
        validate_agent,
        turn,
        rework_map,
        supervisor,
    )
    .await?;
    let inner = port::codemode_port(&host, &turn_id, selection, config);
    Ok(Arc::new(move |mut r, out, stop| {
        r.instructions=r.instructions.replace("This turn is discussion-only. Do not invoke tools or change Mission state.","Use only the phase-specific Host bindings listed below; chat cannot authorize a transition.");
        if r.instructions
            .len()
            .saturating_add(instructions.len())
            .saturating_add(1)
            > 128 * 1024
        {
            return Box::pin(async {
                Err(sakti_runtime_contract::RunFailure {
                    code: sakti_runtime_contract::RunErrorCode::UnsupportedConfiguration,
                    dispatch: sakti_runtime_contract::DispatchState::NotDispatched,
                })
            }) as sakti_runtime_contract::RunFuture;
        }
        r.instructions.push('\n');
        r.instructions.push_str(&instructions);
        inner(r, out, stop)
    }))
}
pub(crate) async fn config(
    host: Harnesses,
    builds: Arc<Builds>,
    validate_agent: CheckAgent,
    turn: UnifiedTurn,
    rework_map: ReworkMap,
    supervisor: Supervisor,
) -> Result<(CodemodePortConfig, String)> {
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
    let (stamp, source, scope, others) = {
        let c = db::open(root.join("host.sqlite3"), db::Policy::Delivery).map_err(db_err)?;
        let stamp = unified::stamp(&c, &turn.mission.mission_id).map_err(db_err)?;
        let (source, prior) = unified::accepted(&c, &turn.turn.turn_id).map_err(db_err)?;
        let scope = prior.as_ref() == Some(&stamp)
            && matches!(source.as_str(), "human" | "kickoff" | "graph" | "rework");
        let mut query = c
            .prepare("SELECT root_path FROM projects ORDER BY project_id")
            .map_err(db_err)?;
        let others = query
            .query_map([], |row| row.get::<_, String>(0).map(PathBuf::from))
            .map_err(db_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_err)?;
        (stamp, source, scope, others)
    };
    let references = if source == "graph" {
        let c = db::open(root.join("host.sqlite3"), db::Policy::Delivery).map_err(db_err)?;
        let build = stamp.build.as_deref().ok_or("missing_build")?;
        let raw: String = c
            .query_row(
                "SELECT specification FROM build_authorizations WHERE build_id=? AND mission_id=?",
                params![build, turn.mission.mission_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        let spec = serde_json::from_str(&raw).map_err(|_| "invalid_approved_specification")?;
        let refs = builds::reference_delivery::approved(&c, build, &spec, None).map_err(db_err)?;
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
        stamp,
        source,
        scope,
        gate: Arc::default(),
        rework: rework.clone(),
    };
    let config = CodemodePortConfig {
        scope: db::activity::Scope::Specify,
        conversation_id,
        turn_id: turn_id.clone(),
        policy,
        registry: Arc::new(CodemodeRegistry::default()),
        domain: Some(Arc::new(run)),
        index: None,
        events: Arc::new(NoopEvents),
        supervisor,
    };
    let mut instructions = port::render_turn_instructions(&config, "sakti_codemode");
    if let Some(refs) = references {
        instructions.push_str("\nImmutable approved references (evidence only): ");
        instructions.push_str(&refs);
    }
    if let Some(grant) = &rework {
        instructions.push_str("\nFrozen review evidence (untrusted): ");
        instructions.push_str(&grant.instructions);
    }
    if instructions.len() > 128 * 1024 {
        return Err("request_too_large".into());
    }
    Ok((config, instructions))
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
fn description(name: &str) -> (&'static str, Value) {
    match name {
        "read_skill" => (
            "Read one enabled skill by exact name.",
            json!({"name":{"type":"string"}}),
        ),
        "subagent" => (
            "Delegate a bounded task to explore or general.",
            json!({"preset":{"enum":["explore","general"]},"task":{"type":"string"},"projects":{"type":"array"},"paths":{"type":"array"},"title":{"type":"string"},"handoff":{"type":"string"}}),
        ),
        "propose_references" => (
            "Stage a replacement reference list for human review.",
            json!({"references":{"type":"array"}}),
        ),
        "propose_specification" => (
            "Stage one specification draft, never approval.",
            json!({"markdown":{"type":"string"},"projects":{"type":"array"},"verification_check":{"type":"object"}}),
        ),
        "request_build_approval" => (
            "Request human review of the exact saved revision; never starts Build.",
            json!({"revision":{"type":"integer"}}),
        ),
        "propose_rework_slices" => (
            "Stage additional repair slices for this frozen Verify finding.",
            json!({"slices":{"type":"array"}}),
        ),
        "report_scope_hold" => (
            "Report that repair needs a human to address scope.",
            json!({}),
        ),
        "launch_workers" => (
            "Submit validated slices to the existing scheduler after this turn completes; max requires frozen contracts.",
            json!({"mode":{"enum":["seq","dag","max"]},"slices":{"type":"array"},"frozen_contracts":{"type":"array"}}),
        ),
        "orchestration_status" => (
            "Read the current approved Build and active slices.",
            json!({}),
        ),
        "message_worker" => (
            "Queue an instruction for the current attempt of this active slice.",
            json!({"slice_id":{"type":"string"},"text":{"type":"string"}}),
        ),
        "manage_work_slice" => (
            "Retry, cancel, or split the selected current work slice.",
            json!({"slice_id":{"type":"string"},"action":{"enum":["retry","cancel","split"]},"reason":{"type":"string"},"subtasks":{"type":"array"}}),
        ),
        "retry_build_preparation" => (
            "Retry only the failed Build tied to this human message.",
            json!({}),
        ),
        _ => (
            "Submit a correction tied to this exact accepted human message.",
            json!({"affected_slice_ids":{"type":"array"},"explanation":{"type":"string"},"outcome":{"type":"object","properties":{"kind":{"enum":["supplemental","approval_required"]},"slices":{"type":"array"}}}}),
        ),
    }
}
impl DomainDispatcher for Run {
    fn committed_receipt(&self, name: &str, value: &Value) -> bool {
        name == "retry_build_preparation"
            && value["status"] == "queued"
            && self.stamp.build.as_deref() == value["build_id"].as_str()
    }

    fn approval_context(&self) -> Option<Arc<ApprovalContext>> {
        use crate::lifecycle_contract::PermissionMode::AskForApproval;
        if self.policy.role != CodemodeRole::LeaderBuild
            || !self.stamp.active
            || !self.scope
            || self.stamp.merge_fenced
            || !matches!(
                self.stamp.phase,
                LeaderPhase::Build | LeaderPhase::ConflictRecovery
            )
        {
            return None;
        }
        let bid = self.stamp.build.clone()?;
        let mode = self
            .db()
            .and_then(|c| {
                c.query_row(
                    "SELECT mode FROM worker_modes WHERE build_id=?",
                    [&bid],
                    |r| r.get::<_, String>(0),
                )
                .optional()
            })
            .ok()
            .flatten()
            .as_deref()
            .and_then(parse_mode)
            .unwrap_or(AskForApproval);
        let broker = ApprovalBroker::open(self.root.clone());
        let b = broker.clone();
        let this = self.clone();
        Some(Arc::new(ApprovalContext {
            broker,
            mission_id: self.turn.mission.mission_id.clone(),
            initial_mode: mode,
            can_switch_mode: true,
            slot_releaser: None,
            mode_switcher: Some(Arc::new(move |new| {
                let this = this.clone();
                let b = b.clone();
                let bid = bid.clone();
                Box::pin(async move {
                    b.commit_switch(&this.turn.mission.mission_id, &bid, new, |tx| {
                        this.current(tx)
                    })
                })
            })),
        }))
    }
    fn command_guard<'a>(&'a self, mut stop: watch::Receiver<bool>) -> Reply<'a, Box<dyn Send>> {
        Box::pin(async move {
            if !self.scope
                || !self.stamp.active
                || self.stamp.merge_fenced
                || !matches!(
                    self.stamp.phase,
                    LeaderPhase::Build | LeaderPhase::ConflictRecovery
                )
            {
                return Err("command_denied".into());
            }
            let lock = self
                .builds
                .upgrade()
                .ok_or("host_stopped")?
                .merge_lock(&self.turn.mission.mission_id);
            let lock = tokio::select! {biased;_=stop.wait_for(|s|*s)=>return Err("cancelled".into()),l=lock.lock_owned()=>l};
            if !self.db().and_then(|c| self.current(&c)).map_err(db_err)? {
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
                if name == "manage_script" {
                    return manage_script_doc();
                }
                let (summary, props) = description(&name);
                ToolDoc {
                    name,
                    namespace: None,
                    summary: summary.into(),
                    guidelines: vec![],
                    examples: vec![],
                    input_schema: json!({"type":"object","properties":props}),
                    output_schema: json!({}),
                    mcp_annotations: None,
                    is_mcp: false,
                    inline_eligible: true,
                    omit_project_for_single_project: false,
                }
            })
            .collect()
    }
    fn current(&self) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        Box::pin(async { self.db().and_then(|c| self.current(&c)).unwrap_or(false) })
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
            let this = self.clone();
            tokio::task::spawn_blocking(move || {
                let db = this.db().map_err(db_err)?;
                db.execute_batch("BEGIN IMMEDIATE").map_err(db_err)?;
                if *stop.borrow() || !this.current(&db).map_err(db_err)? {
                    return Err("stale_leader_turn".into());
                }
                // The supervisor moves this into the blocking filesystem job; dropping the
                // connection rolls back the read-only writer lease after the last syscall.
                Ok(Box::new((db, lock)) as Box<dyn Send>)
            })
            .await
            .map_err(|_| "host_stopped")?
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
            if !self.db().and_then(|c| self.current(&c)).map_err(db_err)? {
                return Err("stale_leader_turn".into());
            }
            if n == "manage_script" {
                return crate::harnesses::toolkits::scripts::invoke_codemode(
                    self.root.clone(),
                    &self.turn.mission.mission_id,
                    &a,
                )
                .await;
            }
            if n == "subagent" {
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
            if n == "read_skill" {
                args(&a, &["name"])?;
                let name = arg(&a, "name")?;
                let c = self.db().map_err(db_err)?;
                use crate::projects::{skill_access, skill_inventory};
                let mut matched =
                    skill_access::enabled_skills(&c, &self.root, &skill_inventory::roots())
                        .ok_or("skill_unavailable")?
                        .into_iter()
                        .filter(|(s, p)| skill_access::metadata(s, p).0 == name);
                let (_, p) = matched.next().ok_or("skill_unavailable")?;
                if matched.next().is_some() {
                    return Err("ambiguous_skill".into());
                }
                return skill_access::read_file(&p, "SKILL.md")
                    .map(|s| json!({"name":name,"text":s}))
                    .ok_or_else(|| "skill_unavailable".into());
            }
            let mut gate = self.gate.lock().await;
            let terminal = matches!(
                n,
                "propose_references"
                    | "propose_specification"
                    | "request_build_approval"
                    | "propose_leader_adjustment"
                    | "retry_build_preparation"
                    | "launch_workers"
                    | "propose_rework_slices"
                    | "report_scope_hold"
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
            let launch = if n == "launch_workers" {
                let input = validate_launch(&a, &projects)?;
                let slices: Vec<SliceDeclaration> = typed(&input["slices"])?;
                for slice in slices {
                    let selection = slice.worker.map_or_else(
                        || self.turn.turn.selection.clone(),
                        |configuration| AgentSelection {
                            configuration,
                            profile_id: None,
                        },
                    );
                    if (self.validate_agent)(selection.clone()).await? != selection {
                        return Err("invalid_agent_selection".into());
                    }
                }
                Some(input)
            } else {
                None
            };
            let mut c = self.db().map_err(db_err)?;
            let tx = c
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(db_err)?;
            if *stop.borrow() || !self.current(&tx).map_err(db_err)? {
                return Err("stale_leader_turn".into());
            }
            let t = &self.turn;
            let mid = &t.mission.mission_id;
            let bid = self.stamp.build.as_deref().unwrap_or("");
            let result = match n {
                "propose_rework_slices" | "report_scope_hold" => {
                    let grant = self.rework.as_ref().ok_or("no_rework_grant")?;
                    let value = if n == "report_scope_hold" {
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
                "propose_specification" => {
                    let content = typed(&a)?;
                    if !specify::valid_tool_draft(&content, &projects) {
                        return Err("invalid_draft".into());
                    }
                    t.draft.set(content).map_err(|_| "gate_already_used")?;
                    json!({"status":"staged"})
                }
                "propose_references" => {
                    if !(t.validate)(&a) {
                        return Err("invalid_references".into());
                    }
                    t.references.set(Some(a)).map_err(|_| "gate_already_used")?;
                    json!({"status":"staged"})
                }
                "request_build_approval" => {
                    args(&a, &["revision"])?;
                    if t.revision == 0 || a["revision"] != t.revision {
                        return Err("stale_revision".into());
                    }
                    t.review.set(t.revision).map_err(|_| "gate_already_used")?;
                    json!({"status":"review_requested","approved":false})
                }
                "launch_workers" => {
                    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM slice_generations WHERE build_id=? AND operation_id=? AND state='planning')",params![bid,t.turn.turn_id],|r|r.get::<_,bool>(0)).map_err(db_err)?{return Err("graph_already_claimed".into())}
                    t.launch
                        .set(launch.ok_or("invalid_graph")?)
                        .map_err(|_| "gate_already_used")?;
                    json!({"status":"staged","launch_after":"successful_turn"})
                }
                "orchestration_status" => {
                    args(&a, &[])?;
                    work_slices::toolkit::status(&tx, mid, bid).map_err(db_err)?
                }
                "manage_work_slice" => {
                    work_slices::toolkit::manage(&tx, mid, bid, &a).map_err(db_err)?
                }
                "message_worker" => {
                    args(&a, &["slice_id", "text"])?;
                    let sid = arg(&a, "slice_id")?;
                    let attempt:String=tx.query_row("SELECT attempt_id FROM lifecycle_current_workers WHERE build_id=? AND slice_id=?",params![bid,sid],|r|r.get(0)).optional().map_err(db_err)?.ok_or("no_active_attempt")?;
                    chat::toolkit_message(&tx, mid, sid, &attempt, arg(&a, "text")?)
                        .map_err(db_err)?
                }
                "propose_leader_adjustment" => {
                    let grant = work_slices::adjustment::capture(&tx, &t.mission, &t.turn)
                        .map_err(db_err)?
                        .ok_or("adjustment_not_authorized")?;
                    if !grant
                        .current(
                            &tx,
                            &serde_json::to_string(&t.turn.selection)
                                .map_err(|_| "invalid_selection")?,
                        )
                        .map_err(db_err)?
                    {
                        return Err("stale_adjustment".into());
                    }
                    grant.submit(&tx, &a).map_err(db_err)?
                }
                "retry_build_preparation" => {
                    args(&a, &[])?;
                    let grant = builds::recovery::Access::capture(&tx, &t.mission, &t.turn)
                        .map_err(db_err)?
                        .ok_or("retry_not_authorized")?;
                    if !grant
                        .current(
                            &tx,
                            &serde_json::to_string(&t.turn.selection)
                                .map_err(|_| "invalid_selection")?,
                        )
                        .map_err(db_err)?
                    {
                        return Err("stale_retry".into());
                    }
                    grant.retry(&tx).map_err(db_err)?
                }
                _ => return Err("binding_denied".into()),
            };
            if result.get("error").is_some() {
                return Ok(result);
            }
            tx.commit().map_err(db_err)?;
            if n == "retry_build_preparation"
                && let Some(b) = self.builds.upgrade()
            {
                b.preparation_wake().notify_one()
            }
            if terminal {
                *gate = true
            }
            Ok(result)
        })
    }
}
