//! A provider gets one operation-bound script runner, not a generic native toolkit.
use super::super::{Grant, Harnesses};
use super::{
    CodemodeRegistry,
    declarations::{
        CODEMODE_TOOL_DESCRIPTION, CODEMODE_TOOL_NAME, ToolDoc, codemode_tool_input_schema,
    },
    paths::PathPolicy,
    roles::CodemodeRole,
    supervisor::{
        DomainDispatcher, LocalIndex, RunContext, Supervisor, SupervisorEvents, WriteLeaseFuture,
        ws_scope,
    },
};
use crate::db::activity::Scope;
use sakti_protocol::{
    AgentSelection, ApprovalStatus, CodemodeScriptSummary, CodemodeWsEvent, ConversationScope,
    PendingApprovalCard, ToolActivity,
};
use sakti_runtime_contract::{
    DispatchState, RunErrorCode, RunFailure, RunPort, RunPurpose, RunRequest,
    prompts::tools::codemode::BASH_OUTPUT_FILTER,
};
use serde_json::{Value, json};
use std::{future::Future, pin::Pin, sync::Arc};
use tokio::sync::watch;

#[path = "turn_environment.rs"]
mod turn_environment;
pub(crate) use super::super::subagents::run_codemode_subagent;
pub(crate) use turn_environment::bash_environment;

pub(crate) struct CodemodePortConfig {
    pub(crate) scope: Scope,
    pub(crate) conversation_id: String,
    pub(crate) turn_id: String,
    pub(crate) policy: Arc<PathPolicy>,
    pub(crate) registry: Arc<CodemodeRegistry>,
    pub(crate) domain: Option<Arc<dyn DomainDispatcher>>,
    pub(crate) index: Option<Arc<dyn LocalIndex>>,
    pub(crate) events: Arc<dyn SupervisorEvents>,
    pub(crate) supervisor: Supervisor,
}

pub(crate) fn onboarding_pi_cwd(root: &std::path::Path, mission: uuid::Uuid) -> std::path::PathBuf {
    root.join(format!("onboarding-pi-{mission}"))
}

fn canonical_v4(value: &str) -> Option<uuid::Uuid> {
    uuid::Uuid::parse_str(value).ok().filter(|id| {
        id.get_version_num() == 4
            && id.get_variant() == uuid::Variant::RFC4122
            && id.to_string() == value
    })
}

impl CodemodePortConfig {
    pub(crate) fn model_turn_view(&self) -> Option<crate::plan::native::TurnView> {
        turn_environment::view(self)
    }

    fn source_catalog(&self) -> CodemodeRegistry {
        let mut registry = (*self.registry).clone();
        registry.index_scope = Some(!self.policy.projects.is_empty());
        let has_authority = self
            .domain
            .as_ref()
            .and_then(|domain| domain.approval_context())
            .is_some();
        registry
            .tools
            .retain(|name, tool| !tool.is_mcp && (name != "bash" || has_authority));
        registry
    }

    fn effective_policy(&self) -> Arc<PathPolicy> {
        self.domain
            .as_ref()
            .map_or_else(|| self.policy.clone(), |d| d.effective_policy(&self.policy))
    }

    // Unlike the VM binding set (which may support later takeovers), this is
    // a point-in-time *presentation* projection, matching api() discovery.
    fn model_source(
        &self,
        effective: &PathPolicy,
    ) -> (CodemodeRegistry, Option<super::paths::BashWorkdirs>) {
        let mut registry = self.source_catalog();
        registry.index_scope = Some(!effective.projects.is_empty());
        registry.multiple_projects = effective.projects.len() > 1;
        let dirs = registry
            .visible(effective.role)
            .any(|d| d.name == "bash")
            .then(|| effective.bash_workdirs())
            .filter(|d| !d.choices.is_empty());
        if dirs.is_none() {
            registry.tools.remove("bash");
        }
        (registry, dirs)
    }

    pub(crate) fn descriptor_description(&self) -> String {
        let effective = self.effective_policy();
        let role = effective.role;
        let has_authority = self
            .domain
            .as_ref()
            .and_then(|d| d.approval_context())
            .is_some();
        let domain_names = self
            .domain
            .as_ref()
            .map(|d| d.names(role))
            .unwrap_or_default();
        let (source, dirs) = self.model_source(&effective);
        describe_grant(
            &source,
            role,
            !effective.projects.is_empty(),
            has_authority,
            &domain_names,
            dirs.as_ref().is_some_and(|d| d.default_cwd.is_some()),
        )
    }

    pub(crate) fn context(&self) -> RunContext {
        RunContext {
            scope: self.scope,
            conversation_id: self.conversation_id.clone(),
            turn_id: self.turn_id.clone(),
            policy: self.policy.clone(),
            registry: self.registry.clone(),
            domain: self.domain.clone(),
            index: self.index.clone(),
            events: self.events.clone(),
        }
    }

    pub(in super::super) fn matches(
        &self,
        op: &str,
        req: &RunRequest,
        stable_session_cwd: bool,
        worker_store: Option<&std::path::Path>,
    ) -> bool {
        use CodemodeRole::*;
        if stable_session_cwd
            && matches!(
                self.policy.role,
                Verify | Assessment | SubagentExplore | SubagentGeneral
            )
            && canonical_v4(op).is_none()
        {
            return false;
        }
        if self.policy.role == Assessment {
            let subdir = match req.purpose {
                RunPurpose::Proposal => "proposal-cwd",
                RunPurpose::Specify => "leader-cwd",
                _ => return false,
            };
            let session_matches = if stable_session_cwd {
                canonical_v4(&self.conversation_id).is_some()
                    && req.cwd == req.data_dir.join(subdir).join(&self.conversation_id)
            } else {
                req.history.is_empty()
            };
            return matches!(self.scope, Scope::Specify)
                && self.turn_id == op
                && session_matches
                && req.cwd.parent() == Some(req.data_dir.join(subdir).as_path())
                && super::super::super::roles::private_empty(&req.cwd).is_ok();
        }
        let cwd = match self.scope {
            Scope::Plan => req.data_dir.join("plan-cwd"),
            Scope::Specify if stable_session_cwd => {
                let Some(mission) = canonical_v4(&self.conversation_id) else {
                    return false;
                };
                req.data_dir.join(format!("specify-runtime-{mission}"))
            }
            Scope::Specify => req.data_dir.join("specify-runtime"),
            Scope::Onboarding if stable_session_cwd => {
                let Some(mission) = canonical_v4(&self.conversation_id) else {
                    return false;
                };
                match req.selection.configuration.agent_id.as_str() {
                    "pi" => onboarding_pi_cwd(&req.data_dir, mission),
                    agent @ ("codex" | "mistral-vibe") => {
                        req.data_dir.join(format!("onboarding-{agent}-{mission}"))
                    }
                    _ => return false,
                }
            }
            Scope::Onboarding => req.data_dir.join(format!("onboarding-{op}")),
            Scope::Verify | Scope::Subagent if stable_session_cwd => {
                let Some(id) = canonical_v4(&self.conversation_id) else {
                    return false;
                };
                if matches!(self.scope, Scope::Verify) {
                    req.data_dir.join(format!("verify-session-{id}"))
                } else {
                    req.data_dir.join(format!("subagent-{id}"))
                }
            }
            Scope::Verify => req.data_dir.join(format!("verify-{op}")),
            Scope::Subagent => req.data_dir.join(format!("subagent-{op}")),
            Scope::Worker => worker_store.map_or_else(
                || req.data_dir.join(format!("worker-{op}")),
                |store| store.join("cwd"),
            ),
        };
        self.turn_id == op
            && req.cwd == cwd
            && (stable_session_cwd
                || !matches!(self.scope, Scope::Verify | Scope::Subagent)
                || req.history.is_empty())
            && matches!(
                (self.scope, self.policy.role, req.purpose),
                (Scope::Plan, Captain, RunPurpose::Plan)
                    | (Scope::Onboarding, ProjectOnboarding, RunPurpose::Onboarding)
                    | (
                        Scope::Specify,
                        LeaderSpecify | LeaderBuild | LeaderDone,
                        RunPurpose::Specify
                    )
                    | (
                        Scope::Subagent,
                        SubagentExplore | SubagentGeneral,
                        RunPurpose::Subagent
                    )
                    | (Scope::Worker, BuildWorker, RunPurpose::Worker)
                    | (Scope::Verify, Verify, RunPurpose::Verify)
            )
    }

    pub(in super::super) async fn call(
        &self,
        args: Value,
        stop: watch::Receiver<bool>,
        grant: Arc<Grant>,
    ) -> Value {
        let previews = !grant.private_instructions();
        let trace = grant.raw_slot().and_then(|s| s.get()).cloned();
        let session = grant
            .approval_session
            .lock()
            .ok()
            .and_then(|key| key.clone());
        let mut ctx = self.context();
        if let Some(index) = grant.index.get() {
            ctx.index = Some(index.clone());
        }
        ctx.domain = Some(Arc::new(Fenced {
            grant,
            inner: ctx.domain,
        }));
        match self
            .supervisor
            .execute_traced(ctx, args, stop, trace, previews, session.as_deref())
            .await
        {
            Ok(out) => json!({
                "content": [{"type": "text", "text": out.model_text}],
                "structuredContent": {
                    "script_id": out.script_id, "status": out.status, "truncated": out.truncated,
                    "overflow_artifact_id": out.overflow_artifact_id, "duration_ms": out.duration_ms
                },
                "isError": false
            }),
            Err(error) => json!({
                "content": [{"type": "text", "text": error}],
                "structuredContent": {"code": "script_rejected"},
                "isError": true
            }),
        }
    }
}

pub(crate) fn render_turn_instructions(
    config: &CodemodePortConfig,
    transport_tool_name: &str,
) -> String {
    let effective = config.effective_policy();
    let mut instructions = config
        .model_source(&effective)
        .0
        .render_granted_prompt_instructions(
            config.policy.role,
            transport_tool_name,
            &turn_environment::granted_docs(config),
            effective
                .projects
                .first()
                .map(|project| project.project_id.as_str()),
        );
    if let Some(domain) = &config.domain {
        let names = domain.names(config.policy.role);
        instructions
            .push_str("\nAdditional scoped Host functions (discover signatures with api()): ");
        instructions.push_str(&names.join(", "));
        if names.iter().any(|n| n == "skill.read")
            && let Some(skills) = super::super::skill_prompt_catalog(&config.policy.host_data_dir)
        {
            instructions.push('\n');
            instructions.push_str(&skills);
        }
    }
    instructions
}

struct WsBridgeEvents {
    host: Harnesses,
    scope: ConversationScope,
    id: String,
    turn_id: String,
    inner: Arc<dyn SupervisorEvents>,
}

impl SupervisorEvents for WsBridgeEvents {
    fn index_status(&self, event: CodemodeWsEvent) {
        self.host
            .ws_publish(self.scope, &self.id, &self.turn_id, event);
    }
    fn on_approval_pending(&self, approval: PendingApprovalCard, ordinal: u32) {
        self.inner.on_approval_pending(approval.clone(), ordinal);
        self.host.ws_publish(
            self.scope,
            &self.id,
            &self.turn_id,
            CodemodeWsEvent::ApprovalPending {
                approval,
                ordinal: Some(ordinal),
            },
        );
    }

    fn on_approval_resolved(&self, approval_id: &str, status: ApprovalStatus) {
        self.inner.on_approval_resolved(approval_id, status);
        self.host.ws_publish(
            self.scope,
            &self.id,
            &self.turn_id,
            CodemodeWsEvent::ApprovalResolved {
                approval_id: approval_id.into(),
                status,
            },
        );
    }

    fn on_script_updated(&self, script: CodemodeScriptSummary) {
        self.inner.on_script_updated(script.clone());
        self.host.ws_publish(
            self.scope,
            &self.id,
            &self.turn_id,
            CodemodeWsEvent::ScriptUpdated { script },
        );
    }

    fn on_tool_started(&self, tool: ToolActivity) {
        self.inner.on_tool_started(tool.clone());
        self.host.ws_publish(
            self.scope,
            &self.id,
            &self.turn_id,
            CodemodeWsEvent::ToolStarted { tool },
        );
    }

    fn on_tool_finished(&self, tool: ToolActivity) {
        self.inner.on_tool_finished(tool.clone());
        self.host.ws_publish(
            self.scope,
            &self.id,
            &self.turn_id,
            CodemodeWsEvent::ToolFinished { tool },
        );
    }

    fn on_tool_session_approved(&self, ordinal: u32) {
        self.inner.on_tool_session_approved(ordinal);
        self.host.ws_publish(
            self.scope,
            &self.id,
            &self.turn_id,
            CodemodeWsEvent::ToolSessionApproved { ordinal },
        );
    }

    fn on_tool_dispatched(&self, ordinal: u32) {
        self.inner.on_tool_dispatched(ordinal);
        self.host.ws_publish(
            self.scope,
            &self.id,
            &self.turn_id,
            CodemodeWsEvent::ToolDispatched { ordinal },
        );
    }
}

pub(crate) fn codemode_port(
    host: &Harnesses,
    operation: &str,
    selection: AgentSelection,
    config: CodemodePortConfig,
) -> RunPort {
    codemode_port_with_session(host, operation, selection, config, None)
}

pub(crate) fn codemode_port_with_session(
    host: &Harnesses,
    operation: &str,
    selection: AgentSelection,
    mut config: CodemodePortConfig,
    mut onboarding_pi: Option<crate::plan::native::NativePlan>,
) -> RunPort {
    // Some callers own only the provider Checkpoint, not a role continuity
    // ledger. Cross a real restart without adding fields to frozen provider
    // checkpoint formats. Never import a receipt by session ID alone.
    let companion = onboarding_pi
        .as_mut()
        .filter(|p| p.delivery.is_some() && !p.owner_saves_view)
        .map(|p| turn_environment::CheckpointViewCache::prepare(&config, p));
    config.registry = Arc::new(config.source_catalog());
    let scope = ws_scope(config.scope);
    let conversation_id = config.conversation_id.clone();
    let turn_id = config.turn_id.clone();
    config.events = Arc::new(WsBridgeEvents {
        host: host.clone(),
        scope,
        id: conversation_id.clone(),
        turn_id: turn_id.clone(),
        inner: config.events,
    });
    let provider_error = onboarding_pi
        .as_ref()
        .map(|plan| plan.provider_error_detail.clone());
    let inner = super::super::codemode(host, operation, selection, config, onboarding_pi);
    let ws_host = host.clone();
    Arc::new(move |request, events, stop| {
        let inner = inner.clone();
        let ws_host = ws_host.clone();
        let companion = companion.clone();
        let provider_error = provider_error.clone();
        let conversation_id = conversation_id.clone();
        let turn_id = turn_id.clone();
        Box::pin(async move {
            ws_host.ws_publish(
                scope,
                &conversation_id,
                &turn_id,
                CodemodeWsEvent::TurnStarted,
            );
            let result = inner(request, events, stop).await;
            if result.is_ok()
                && let Some(companion) = companion
            {
                let _ = tokio::task::spawn_blocking(move || companion.accepted()).await;
            }
            match &result {
                Ok(_) => ws_host.ws_publish(
                    scope,
                    &conversation_id,
                    &turn_id,
                    CodemodeWsEvent::TurnFinished {
                        status: "completed".into(),
                        error: None,
                        error_detail: None,
                    },
                ),
                Err(failure) => ws_host.ws_publish(
                    scope,
                    &conversation_id,
                    &turn_id,
                    CodemodeWsEvent::TurnFinished {
                        status: if matches!(failure.code, RunErrorCode::Cancelled) {
                            "cancelled"
                        } else {
                            "failed"
                        }
                        .into(),
                        error_detail: provider_error.and_then(|slot| slot.get().cloned()),
                        error: Some(
                            match failure.code {
                                RunErrorCode::IndexUnavailable => "index_unavailable",
                                RunErrorCode::Unavailable | RunErrorCode::StartupBusy => {
                                    "unavailable"
                                }
                                RunErrorCode::AuthRequired => "auth_required",
                                RunErrorCode::SubscriptionInactive => "subscription_inactive",
                                RunErrorCode::UnsupportedConfiguration => {
                                    "unsupported_configuration"
                                }
                                RunErrorCode::PolicyUnsupported => "policy_unsupported",
                                RunErrorCode::Protocol => "protocol",
                                RunErrorCode::ProviderFailed => "provider_failed",
                                RunErrorCode::Timeout => "timeout",
                                RunErrorCode::ReplyTooLarge => "reply_too_large",
                                RunErrorCode::Cancelled => "cancelled",
                            }
                            .into(),
                        ),
                    },
                ),
            }
            result
        })
    })
}

#[cfg(test)]
pub(crate) fn render_descriptor_description(
    base_registry: &CodemodeRegistry,
    role: CodemodeRole,
    has_projects: bool,
    has_authority: bool,
    domain_names: &[String],
) -> String {
    // Historical catalog fixture models one usable, default worktree.
    describe_grant(
        base_registry,
        role,
        has_projects,
        has_authority,
        domain_names,
        has_projects,
    )
}

fn describe_grant(
    base_registry: &CodemodeRegistry,
    role: CodemodeRole,
    has_projects: bool,
    has_authority: bool,
    domain_names: &[String],
    default_cwd: bool,
) -> String {
    let mut registry = base_registry.clone();
    registry.index_scope = Some(has_projects);
    let mut bare = std::collections::BTreeSet::new();
    let mut groups = std::collections::BTreeSet::new();
    for t in registry
        .visible(role)
        .filter(|t| !t.is_mcp && (t.name != "bash" || has_authority))
    {
        if let Some(ns) = &t.namespace {
            groups.insert(ns.clone());
        } else {
            bare.insert(t.name.clone());
        }
    }
    for name in domain_names {
        if let Some((group, _)) = name.split_once('.') {
            groups.insert(group.to_owned());
        } else {
            bare.insert(name.clone());
        }
    }
    let mut out = String::from(CODEMODE_TOOL_DESCRIPTION);
    if bare.contains("bash") {
        out.push('\n');
        out.push_str(BASH_OUTPUT_FILTER.trim_end());
        if default_cwd {
            out.push_str("\nRun shell commands with bash({command: ...}) inside code.");
        }
        out.push_str("\nUse the Bash example in the current Host environment; choose an offered cwd when there is no default.");
    }
    if !bare.is_empty() {
        out.push_str("\nTools: ");
        out.push_str(&bare.into_iter().collect::<Vec<_>>().join(", "));
        out.push('.');
    }
    if !groups.is_empty() {
        out.push_str("\nGroups: ");
        out.push_str(&groups.into_iter().collect::<Vec<_>>().join(", "));
        out.push('.');
    }
    out
}

pub(in super::super) fn descriptor_for(config: &super::super::ObservedPort) -> Value {
    let mut description = config.descriptor_description();
    if let Some(update) = &config.timeout_descriptor_update {
        // Timeout Ready::Recover deliberately bypasses even Worker chat
        // reconstruction. Keep the current facts in its existing discovery channel.
        description.push_str("\n\n");
        description.push_str(update);
    }
    json!({
        "name": CODEMODE_TOOL_NAME,
        "description": description,
        "inputSchema": codemode_tool_input_schema()
    })
}

pub(crate) fn unavailable() -> RunPort {
    Arc::new(|_, _, _| {
        Box::pin(async {
            Err(RunFailure {
                code: RunErrorCode::PolicyUnsupported,
                dispatch: DispatchState::NotDispatched,
            })
        })
    })
}

struct Fenced {
    grant: Arc<Grant>,
    inner: Option<Arc<dyn DomainDispatcher>>,
}

impl DomainDispatcher for Fenced {
    fn approval_context(&self) -> Option<Arc<super::approvals::ApprovalContext>> {
        self.inner.as_ref().and_then(|d| d.approval_context())
    }

    fn command_guard<'a>(&'a self, cancel: watch::Receiver<bool>) -> WriteLeaseFuture<'a> {
        Box::pin(async move {
            if !self.grant.active().await {
                return Err("Grant revoked".into());
            }
            match &self.inner {
                Some(d) => d.command_guard(cancel).await,
                None => Err("No command grant".into()),
            }
        })
    }
    fn core_write_guard<'a>(&'a self, cancel: watch::Receiver<bool>) -> WriteLeaseFuture<'a> {
        Box::pin(async move {
            if !self.grant.active().await {
                return Err("Grant revoked".into());
            }
            match &self.inner {
                Some(d) => d.core_write_guard(cancel).await,
                None => Ok(Box::new(()) as Box<dyn Send>),
            }
        })
    }

    fn names(&self, role: CodemodeRole) -> Vec<String> {
        self.inner.as_ref().map_or_else(Vec::new, |d| d.names(role))
    }

    fn docs(&self, role: CodemodeRole) -> Vec<ToolDoc> {
        self.inner.as_ref().map_or_else(Vec::new, |d| d.docs(role))
    }

    fn filter_core(&self, name: &str, args: &Value, value: Value) -> Result<Value, String> {
        match &self.inner {
            Some(d) => d.filter_core(name, args, value),
            None => Ok(value),
        }
    }

    fn effective_policy(&self, base: &Arc<PathPolicy>) -> Arc<PathPolicy> {
        match &self.inner {
            Some(d) => d.effective_policy(base),
            None => base.clone(),
        }
    }

    fn current(&self) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        Box::pin(async {
            self.grant.active().await
                && match &self.inner {
                    Some(d) => d.current().await,
                    None => true,
                }
        })
    }

    fn committed_receipt(&self, name: &str, value: &Value) -> bool {
        self.inner
            .as_ref()
            .is_some_and(|domain| domain.committed_receipt(name, value))
    }

    fn dispatch<'a>(
        &'a self,
        role: CodemodeRole,
        name: &'a str,
        args: Value,
        cancel: watch::Receiver<bool>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(async move {
            self.inner
                .as_ref()
                .ok_or("Missing domain binding")?
                .dispatch(role, name, args, cancel)
                .await
        })
    }
}

#[cfg(test)]
#[allow(
    unused_imports,
    reason = "Real-helper integration target injects only the provider transport"
)]
pub(crate) use super::super::subagents::{BindChild, run_child};

#[cfg(test)]
#[allow(dead_code, reason = "Used by the standalone Wave 3 acceptance target")]
pub(crate) async fn fixture_call(
    host: &Harnesses,
    request: &RunRequest,
    mut config: CodemodePortConfig,
    code: &str,
) -> Value {
    use super::super::{Role, Session, grant_for};
    config.events = Arc::new(WsBridgeEvents {
        host: host.clone(),
        scope: ws_scope(config.scope),
        id: config.conversation_id.clone(),
        turn_id: config.turn_id.clone(),
        inner: config.events,
    });
    let config = Arc::new(super::super::ObservedPort::new(config));
    let expected_descriptor = descriptor_for(&config);
    let g = grant_for(
        host,
        &request.attempt_id,
        request.selection.clone(),
        Role::Codemode(config, host.0.assessment_owners.get().copied()),
        None,
    );
    let (_keep, stop) = watch::channel(false);
    g.bind_stop(stop);
    let mut wrong = request.clone();
    wrong.cwd = host.root();
    assert!(!g.claim(&wrong));
    assert!(g.claim(request));
    assert!(!g.claim(request));
    let mut session = Session::new(&g, "fixture");
    assert_eq!(
        session.invoke(None).await.unwrap()["tools"],
        json!([expected_descriptor])
    );
    assert!(
        session
            .invoke(Some(("tool_search", &json!({"query":"read"}))))
            .await
            .is_none()
    );
    let out = session
        .invoke(Some((
            CODEMODE_TOOL_NAME,
            &json!({"code":code,"timeout_ms":20000}),
        )))
        .await
        .unwrap();
    g.revoke();
    assert!(session.invoke(None).await.is_none());
    out
}
