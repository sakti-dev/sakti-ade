//! Plan keeps its two-pass evidence boundary and durable context. Only the
//! shared runtime owns ACP transport, policy, configuration and child lifetime.
use sakti_runtime_contract::prompts;
use std::{
    env,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::Duration,
};

use sakti_protocol::{
    AgentConfiguration, AgentSelection, PlanTurn, PlanTurnErrorCode as Code, ProjectSnapshot,
    ProposalInput,
};
use sakti_runtime_contract::{
    ContextExchange, DispatchState, RunErrorCode as Error, RunEvent, RunFailure, RunPort,
    RunPurpose, RunRequest,
};
use serde_json::Value;
use tokio::{
    sync::{mpsc, watch},
    time::{Instant, timeout_at},
};

use super::{
    explore,
    native::NativePlan,
    private_dir,
    store::{Decision, Store},
};

const PROMPT_TIME: Duration = Duration::from_secs(180);

type Pending = Arc<OnceLock<Option<ProposalInput>>>;
type PlanTools = Arc<
    dyn Fn(&PlanTurn, ProjectSnapshot, super::codemode::CaptainBinding) -> (RunPort, Pending)
        + Send
        + Sync,
>;
type ProjectWarmup = Arc<dyn Fn(&sakti_protocol::Project) + Send + Sync>;

#[derive(Clone)]
pub(crate) struct Harness {
    pub(crate) root: PathBuf,
    pub(crate) run: RunPort,
    pub(crate) plan_tools: Arc<OnceLock<PlanTools>>,
    pub(crate) warm_index: Arc<OnceLock<ProjectWarmup>>,
}

impl Harness {
    pub(super) fn new(root: PathBuf, run: RunPort) -> Result<Self, String> {
        if env::var_os("SAKTI_VIBE_ACP_BIN").is_some_and(|p| !PathBuf::from(p).is_absolute()) {
            return Err("SAKTI_VIBE_ACP_BIN must be an absolute path".into());
        }
        private_dir(&root.join("plan-cwd"))
            .map_err(|error| format!("Could not create dedicated Plan directory: {error}"))?;
        Ok(Self {
            root,
            run,
            plan_tools: Arc::default(),
            warm_index: Arc::default(),
        })
    }
}

pub(crate) fn default_vibe() -> AgentSelection {
    AgentSelection {
        configuration: AgentConfiguration {
            agent_id: "mistral-vibe".into(),
            model: None,
            options: Default::default(),
        },
        profile_id: None,
    }
}

// Operator opt-in only for the final Plan answer. Never change the inventory
// selector, a frozen Mission selection, or the independent reviewer.
pub(crate) fn answer_selection() -> AgentSelection {
    let mut selection = default_vibe();
    if let Ok(model) = env::var("SAKTI_PLAN_PI_MODEL") {
        selection.configuration.agent_id = "pi".into();
        selection.configuration.model = Some(model);
    }
    selection
}

pub(super) struct TurnFailure {
    code: Code,
    project_id: Option<String>,
}

impl TurnFailure {
    pub(super) fn project(id: &str) -> Self {
        Self {
            code: Code::ProjectUnavailable,
            project_id: Some(id.to_owned()),
        }
    }
}

impl From<Code> for TurnFailure {
    fn from(code: Code) -> Self {
        Self {
            code,
            project_id: None,
        }
    }
}

pub(super) async fn run(
    harness: Harness,
    store: Store,
    turn: PlanTurn,
    mut stop: watch::Receiver<bool>,
    shutdown: watch::Receiver<bool>,
) {
    tracing::info!(event = "plan_turn_started", request_id = %turn.request_id, project_count = turn.project_scope.len());
    let native = NativePlan::default();
    let (code, project, decision) = match execute(
        &harness,
        &store,
        &turn,
        &mut stop,
        native.clone(),
    )
    .await
    {
        Ok(decision) => (None, None, decision),
        Err(error) => {
            tracing::warn!(event = "plan_turn_ended", request_id = %turn.request_id, code = ?error.code);
            (Some(error.code), error.project_id, Decision::Automatic)
        }
    };
    if store
        .finish(
            turn.request_id.clone(),
            code,
            project,
            decision,
            native,
            (stop, shutdown),
        )
        .await
        .is_err()
    {
        tracing::error!(event = "plan_finish_store_failed", request_id = %turn.request_id);
    } else if code.is_none() {
        tracing::info!(event = "plan_turn_completed", request_id = %turn.request_id);
    }
}

async fn execute(
    harness: &Harness,
    store: &Store,
    turn: &PlanTurn,
    stop: &mut watch::Receiver<bool>,
    native: NativePlan,
) -> Result<Decision, TurnFailure> {
    let unscoped = turn.project_scope.is_empty();
    // Code Mode reconstructs context from completed Host exchanges.
    let (answer, _) = store
        .answer(turn.request_id.clone(), false)
        .await
        .map_err(|_| Code::HarnessFailed)?
        .ok_or(Code::HarnessAuthRequired)?;
    tracing::debug!(event = "plan_runtime_selected", request_id = %turn.request_id, runtime = %answer.configuration.agent_id);
    let deadline = (!unscoped).then(|| Instant::now() + PROMPT_TIME);
    let history = if harness.plan_tools.get().is_some() {
        // The Code Mode port takes a consistent snapshot of history and current authority.
        Vec::new()
    } else {
        store
            .context(turn.request_id.clone())
            .await
            .map_err(|_| Code::HarnessFailed)?
            .into_iter()
            .map(|(user, assistant)| ContextExchange { user, assistant })
            .collect()
    };
    let mut request = RunRequest {
        attempt_id: turn.request_id.clone(),
        selection: default_vibe(),
        data_dir: harness.root.clone(),
        cwd: harness.root.join("plan-cwd"),
        purpose: RunPurpose::Plan,
        instructions: String::new(),
        history,
        prompt: turn.user_text.clone(),
    };
    if *stop.borrow() {
        return Err(Code::HostInterrupted.into());
    }
    let skills = match crate::projects::workflow_skills::load(
        &harness.root,
        turn.project_scope
            .iter()
            .map(|p| p.project_id.clone())
            .collect(),
        crate::projects::workflow_skills::Role::Captain,
    )
    .await
    {
        Ok(skills) => skills,
        Err(message) => {
            store
                .append(&turn.request_id, &message)
                .await
                .map_err(|_| Code::HarnessFailed)?;
            return Err(Code::HarnessFailed.into());
        }
    };
    let mut context = String::new();
    request.instructions = if let Some(end) = deadline {
        let repos = explore::inventory(store, turn, stop, end).await?;
        let evidence = explore::evidence(&repos, stop, end).await?;
        explore::guard(stop, end)?;
        let selected = explore::labels(&repos);
        let evidence = Value::Array(evidence);
        if harness.plan_tools.get().is_some() {
            context = serde_json::json!({"selected":selected,"evidence":evidence}).to_string();
            prompts::captain_repository_turn(None, &skills)
        } else {
            prompts::captain_repository_turn(
                Some(prompts::CaptainRepositoryContext {
                    selected_projects: &selected,
                    repository_evidence: &evidence,
                }),
                &skills,
            )
        }
    } else {
        prompts::captain_turn(&skills)
    };
    request.selection = answer;
    let (run, pending) = if let Some(tools) = harness.plan_tools.get() {
        let registry = store.projects().await.map_err(|_| Code::HarnessFailed)?;
        let id = turn.request_id.clone();
        request.attempt_id = store
            .run(move |db| super::recovery::physical(db, &id))
            .await
            .map_err(|_| Code::HarnessFailed)?;
        let binding = super::codemode::CaptainBinding {
            selection: request.selection.clone(),
            attempt: request.attempt_id.clone(),
            native,
            context,
        };
        tools(turn, registry, binding)
    } else {
        (harness.run.clone(), Pending::default())
    };
    session(
        &run,
        request,
        Output::Transcript(store, &turn.request_id),
        stop,
        deadline,
    )
    .await?;
    Ok(match pending.get() {
        None => Decision::Automatic,
        Some(None) => Decision::Skip,
        Some(Some(input)) => Decision::Propose(Box::new(input.clone())),
    })
}

enum Output<'a> {
    Selection(&'a mut String),
    Transcript(&'a Store, &'a str),
}

impl Output<'_> {
    async fn append(&mut self, chunk: &str) -> Result<(), Code> {
        match self {
            Self::Selection(text) => {
                text.push_str(chunk);
                Ok(())
            }
            Self::Transcript(store, id) => store
                .append(id, chunk)
                .await
                .map_err(|_| Code::HarnessFailed),
        }
    }
}

fn normalize(failure: RunFailure) -> Code {
    // A possibly dispatched prompt is terminal. Only the adapter may try
    // another candidate, and only before dispatch for the same selection.
    match failure.code {
        Error::Unavailable if failure.dispatch == DispatchState::NotDispatched => {
            Code::HarnessUnavailable
        }
        Error::AuthRequired => Code::HarnessAuthRequired,
        Error::IndexUnavailable => Code::IndexUnavailable,
        Error::Cancelled => Code::HostInterrupted,
        Error::Timeout => Code::HarnessTimeout,
        Error::ReplyTooLarge => Code::ReplyTooLarge,
        _ => Code::HarnessFailed,
    }
}

async fn session(
    run: &RunPort,
    request: RunRequest,
    mut output: Output<'_>,
    stop: &mut watch::Receiver<bool>,
    deadline: Option<Instant>,
) -> Result<(), Code> {
    let end = deadline.unwrap_or_else(|| Instant::now() + PROMPT_TIME);
    explore::guard(stop, end)?;
    let (tx, mut rx) = mpsc::channel(16);
    let (cancel, stopped) = watch::channel(false);
    let result = run(request, tx, stopped);
    let drain = async {
        let mut error = None;
        let mut bytes = 0;
        while let Some(RunEvent::TextDelta(text)) = rx.recv().await {
            if error.is_some() {
                continue;
            }
            bytes += text.len();
            error = if bytes > 32 * 1024 {
                Some(Code::ReplyTooLarge)
            } else {
                output.append(&text).await.err()
            };
            if error.is_some() {
                cancel.send_replace(true);
            }
        }
        error
    };
    let both = async { tokio::join!(result, drain) };
    tokio::pin!(both);
    let interrupted = tokio::select! {
        biased;
        _ = stop.changed() => Code::HostInterrupted,
        result = timeout_at(end, &mut both) => match result {
            Ok((runtime, error)) => {
                return match error {
                    Some(code) => Err(code),
                    None => runtime.map(|_| ()).map_err(normalize),
                };
            }
            Err(_) => Code::HarnessTimeout,
        },
    };
    cancel.send_replace(true);
    // Never detach the producer on timeout/shutdown. Persist buffered deltas
    // before the caller commits its terminal transaction.
    let _ = both.await;
    Err(interrupted)
}

impl Harness {
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn isolated_with(
        &self,
        selection: AgentSelection,
        purpose: RunPurpose,
        attempt_id: String,
        instructions: String,
        prompt: &str,
        mut stop: watch::Receiver<bool>,
        bind: impl FnOnce(&RunRequest, &RunPort) -> RunPort,
    ) -> (String, Result<(), Code>) {
        let mut text = String::new();
        let scope = match purpose {
            RunPurpose::Proposal => "proposal-cwd",
            RunPurpose::Specify => "leader-cwd",
            _ => return (text, Err(Code::HarnessFailed)),
        };
        // A generated, private directory is never a repository or a user path.
        let cwd = self.root.join(scope).join(uuid::Uuid::new_v4().to_string());
        if private_dir(&cwd).is_err() {
            return (text, Err(Code::HarnessFailed));
        }
        let request = RunRequest {
            attempt_id,
            selection,
            data_dir: self.root.clone(),
            cwd,
            purpose,
            instructions,
            history: Vec::new(),
            prompt: prompt.into(),
        };
        let run = bind(&request, &self.run);
        let result = session(&run, request, Output::Selection(&mut text), &mut stop, None).await;
        (text, result)
    }
}
