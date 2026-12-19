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
    },
};
use crate::db::activity::Scope;
use sakti_protocol::AgentSelection;
use sakti_runtime_contract::{
    DispatchState, RunErrorCode, RunFailure, RunPort, RunPurpose, RunRequest,
};
use serde_json::{Value, json};
use std::{future::Future, pin::Pin, sync::Arc};
use tokio::sync::watch;

pub(crate) use super::super::subagents::run_codemode_subagent;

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

impl CodemodePortConfig {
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

    pub(in super::super) fn matches(&self, op: &str, req: &RunRequest) -> bool {
        use CodemodeRole::*;
        let subdir = match self.scope {
            Scope::Plan => "plan-cwd".to_owned(),
            Scope::Specify => "specify-runtime".to_owned(),
            Scope::Onboarding => format!("onboarding-{op}"),
            Scope::Verify => format!("verify-{op}"),
            Scope::Subagent => format!("subagent-{op}"),
            Scope::Worker => format!("worker-{op}"),
        };
        self.turn_id == op
            && req.cwd == req.data_dir.join(subdir)
            && (!matches!(self.scope, Scope::Verify | Scope::Subagent) || req.history.is_empty())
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
        let mut ctx = self.context();
        ctx.domain = Some(Arc::new(Fenced {
            grant,
            inner: ctx.domain,
        }));
        match self.supervisor.execute(ctx, args, stop).await {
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
    let mut instructions = config
        .registry
        .render_prompt_instructions(config.policy.role, transport_tool_name);
    if let Some(domain) = &config.domain {
        instructions
            .push_str("\nAdditional scoped Host functions (discover signatures with api()): ");
        instructions.push_str(&domain.names(config.policy.role).join(", "));
    }
    instructions
}

pub(crate) fn codemode_port(
    host: &Harnesses,
    operation: &str,
    selection: AgentSelection,
    config: CodemodePortConfig,
) -> RunPort {
    super::super::codemode(host, operation, selection, config)
}

pub(in super::super) fn descriptor() -> Value {
    json!({"name": CODEMODE_TOOL_NAME, "description": CODEMODE_TOOL_DESCRIPTION, "inputSchema": codemode_tool_input_schema()})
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

    fn current(&self) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        Box::pin(async {
            self.grant.active().await
                && match &self.inner {
                    Some(d) => d.current().await,
                    None => true,
                }
        })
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

/// Host-selected migration lane. A failed strict launch never invokes the legacy lane.
pub(crate) fn roles_enabled() -> bool {
    std::env::var_os("SAKTI_HOST_CODEMODE_ROLES").as_deref() == Some(std::ffi::OsStr::new("1"))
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
    config: CodemodePortConfig,
    code: &str,
) -> Value {
    use super::super::{Role, Session, grant_for};
    let g = grant_for(
        host,
        &request.attempt_id,
        request.selection.clone(),
        Role::Codemode(Arc::new(config)),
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
        json!([descriptor()])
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
