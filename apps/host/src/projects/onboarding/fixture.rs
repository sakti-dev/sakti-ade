//! Integration seam: substitute only provider selection and its remote response.
//! Each scripted response still crosses the real helper/registry/dispatcher.
//! This module, the helper path override, and the port override are test-only.
use super::{Service, routes};
use crate::harnesses::toolkits::codemode::{port::CodemodePortConfig, supervisor::RunContext};
use sakti_protocol::{AgentConfiguration, AgentSelection, CodemodeScriptStatus};
use sakti_runtime_contract::{
    DispatchState, RunCompletion, RunErrorCode, RunEvent, RunFailure, RunPort,
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

pub(super) fn selection() -> AgentSelection {
    AgentSelection {
        configuration: AgentConfiguration {
            agent_id: "pi".into(),
            model: None,
            options: Default::default(),
        },
        profile_id: None,
    }
}
#[derive(Clone)]
pub(crate) struct Driver {
    pub helper: PathBuf,
    pub scripts: Arc<Mutex<VecDeque<String>>>,
    pub prompts: Arc<Mutex<Vec<String>>>,
}
impl Driver {
    pub(super) fn port(
        &self,
        c: CodemodePortConfig,
        native: crate::plan::native::NativePlan,
    ) -> RunPort {
        let d = self.clone();
        let ctx = RunContext {
            scope: c.scope,
            conversation_id: c.conversation_id,
            turn_id: c.turn_id,
            policy: c.policy,
            registry: c.registry,
            events: c.events,
            domain: c.domain,
            index: c.index,
        };
        Arc::new(move |req, tx, stop| {
            let d = d.clone();
            let native = native.clone();
            let ctx = ctx.clone();
            let sup = c.supervisor.clone();
            Box::pin(async move {
                d.prompts.lock().unwrap().push(format!(
                    "{}\n{}",
                    req.instructions,
                    native.turn_context.as_deref().unwrap_or_default()
                ));
                let code = d
                    .scripts
                    .lock()
                    .unwrap()
                    .pop_front()
                    .expect("one scripted response per provider turn");
                let out = sup
                    .execute(ctx, serde_json::json!({"code": code }), stop.clone())
                    .await
                    .expect("real helper");
                if *stop.borrow() {
                    return Err(RunFailure {
                        code: RunErrorCode::Cancelled,
                        dispatch: DispatchState::Dispatched,
                    });
                }
                tx.send(RunEvent::TextDelta(out.model_text)).await.unwrap();
                if out.status != CodemodeScriptStatus::Completed {
                    return Err(RunFailure {
                        code: RunErrorCode::ProviderFailed,
                        dispatch: DispatchState::Dispatched,
                    });
                }
                Ok(RunCompletion {
                    provider_session_id: None,
                })
            })
        })
    }
}
#[allow(
    dead_code,
    reason = "the onboarding integration test constructs this router"
)]
pub(crate) async fn router(
    root: PathBuf,
    driver: Driver,
    stop: watch::Receiver<bool>,
) -> axum::Router {
    routes(Service {
        agents: crate::agents::open(&root).await.unwrap(),
        harnesses: crate::harnesses::open(&root).unwrap(),
        root: Arc::new(root),
        driver: Some(driver),
        role_recovery: None,
        active: Arc::default(),
        mutations: Arc::default(),
        stop,
    })
}
