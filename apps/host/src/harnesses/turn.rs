//! Shared inputs and results for Host-owned agent turns.
use sakti_protocol::{AgentConfiguration, AgentDescriptor};
use sakti_runtime_contract::{
    DispatchState, RunCompletion, RunErrorCode as E, RunEvent, RunFailure, RunPurpose, RunRequest,
};
use serde_json::{Value, json};
use std::path::Path;
use tokio::sync::{mpsc, watch};

type ChatStream = (
    super::Harnesses,
    sakti_protocol::ConversationScope,
    String,
    String,
);
tokio::task_local! {
    pub(super) static CHAT_STREAM: Option<ChatStream>;
}

/// Some roles are bounded by cancellation and tool limits instead of a total turn timer.
pub(super) async fn run_with_budget<T>(
    role: Option<super::roles::Route>,
    seconds: u64,
    work: impl std::future::Future<Output = Result<T, E>>,
) -> Result<T, E> {
    use super::roles::Route;
    if matches!(
        role,
        Some(Route::Plan | Route::Worker | Route::Verify | Route::Subagent)
    ) {
        work.await
    } else {
        super::toolkits::active_timeout(std::time::Duration::from_secs(seconds), work)
            .await
            .unwrap_or(Err(E::Timeout))
    }
}

pub(super) async fn emit_text(
    tx: &mpsc::Sender<RunEvent>,
    delta: String,
) -> Result<(), mpsc::error::SendError<RunEvent>> {
    // Observe accepted public text at the adapter boundary, before another
    // provider frame can start a tool. The role still owns the text channel.
    let _ = CHAT_STREAM.try_with(|stream| {
        if let Some((host, scope, id, turn_id)) = stream {
            host.ws_publish(
                *scope,
                id,
                turn_id,
                sakti_protocol::CodemodeWsEvent::TextDelta {
                    delta: delta.clone(),
                },
            );
        }
    });
    tx.send(RunEvent::TextDelta(delta)).await
}

pub(super) fn emit_thought_summary(delta: &str) {
    let _ = CHAT_STREAM.try_with(|stream| {
        if let Some((host, scope, id, turn_id)) = stream {
            host.ws_publish(
                *scope,
                id,
                turn_id,
                sakti_protocol::CodemodeWsEvent::ThinkingDelta {
                    delta: delta.into(),
                },
            );
        }
    });
}

pub(super) fn emit_retry(event: sakti_protocol::CodemodeWsEvent) {
    let _ = CHAT_STREAM.try_with(|stream| {
        if let Some((host, scope, id, turn_id)) = stream {
            host.ws_publish(*scope, id, turn_id, event);
        }
    });
}

pub(super) async fn wait_for_launch_retry(
    operation: &str,
    attempt: u32,
    not_before_ms: u64,
    stop: watch::Receiver<bool>,
    shutdown: watch::Receiver<bool>,
) -> Result<(), E> {
    use sakti_protocol::{CodemodeWsEvent, RetryOwner};
    let delay_ms = 3000 * u64::from(attempt);
    tracing::info!(
        event = "host_dispatch_retry_waiting",
        operation,
        attempt,
        delay_ms
    );
    emit_retry(CodemodeWsEvent::RetryWaiting {
        owner: RetryOwner::Host,
        attempt,
        limit: Some(3),
        delay_ms: Some(delay_ms),
    });
    tokio::select! {
        biased;
        _ = stopped(stop) => Err(E::Cancelled),
        _ = stopped(shutdown) => Err(E::Cancelled),
        _ = tokio::time::sleep(super::retry::remaining(not_before_ms)) => {
            emit_retry(CodemodeWsEvent::RetryFinished);
            Ok(())
        }
    }
}

pub(super) async fn stopped(mut rx: watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}
pub(super) fn fail(code: E, sent: bool) -> RunFailure {
    RunFailure {
        code,
        dispatch: if sent {
            DispatchState::Dispatched
        } else {
            DispatchState::NotDispatched
        },
    }
}
pub(super) fn text_input(r: &RunRequest, root: &Path) -> Result<Value, E> {
    if r.data_dir != root
        || !r.cwd.is_absolute()
        || !r.cwd.is_dir()
        || !r.cwd.canonicalize().is_ok_and(|p| {
            p.starts_with(root)
                && p != root
                && !p.components().any(|c| c.as_os_str() == "worktrees")
        })
    {
        return Err(E::UnsupportedConfiguration);
    }
    let id = uuid::Uuid::parse_str(&r.attempt_id)
        .ok()
        .filter(|id| id.get_version_num() == 4 && id.get_variant() == uuid::Variant::RFC4122);
    let c = &r.selection.configuration;
    if id.is_none()
        || r.attempt_id.len() != 36
        || c.agent_id.len() > 64
        || c.options.len() > 32
        || c.model
            .as_ref()
            .is_some_and(|v| v.trim().is_empty() || v.len() > 256)
        || c.options.iter().any(|(k, v)| {
            k.trim().is_empty() || v.trim().is_empty() || k.len() > 64 || v.len() > 256
        })
        || r.selection.profile_id.as_ref().is_some_and(|s| {
            s.len() != 36
                || !uuid::Uuid::parse_str(s).is_ok_and(|id| {
                    id.get_version_num() == 4 && id.get_variant() == uuid::Variant::RFC4122
                })
        })
    {
        return Err(E::UnsupportedConfiguration);
    }
    let lim = match r.purpose {
        // WorkerRun has already bounded the approved task, references and chat.
        // Keep the serialized transport envelope cap below for every purpose.
        RunPurpose::Worker => 256 * 1024,
        RunPurpose::Proposal | RunPurpose::SpecificationDraft => 32768,
        _ => 8192,
    };
    if r.instructions.len() > 128 * 1024
        || r.prompt.is_empty()
        || r.prompt.len() > lim
        || r.history.len() > 32768
        || r.history
            .iter()
            .try_fold(0usize, |n, t| {
                n.checked_add(t.user.len())?.checked_add(t.assistant.len())
            })
            .is_none_or(|n| n > 65536)
    {
        return Err(E::UnsupportedConfiguration);
    }
    let history = r
        .history
        .iter()
        .map(|t| json!({"user":t.user,"assistant":t.assistant}))
        .collect::<Vec<_>>();
    // Prefix literal user input so leading slash commands cannot enter a provider's command UI.
    let payload = json!([{"type":"text","text":r.instructions},{"type":"text","text":format!("Completed Host exchanges (JSON): {}",json!(history))},
        {"type":"text","text":format!("Current user message (JSON string): {}",json!(r.prompt))}]);
    if serde_json::to_vec(&payload).map_err(|_| E::Protocol)?.len()
        + serde_json::to_vec(&r.selection)
            .map_err(|_| E::Protocol)?
            .len()
        + r.attempt_id.len()
        + r.cwd.as_os_str().len()
        + 512
        > 256 * 1024
    {
        return Err(E::UnsupportedConfiguration);
    }
    Ok(payload)
}

pub(super) fn pi_onboarding_input(r: &RunRequest, root: &Path, resumed: bool) -> Result<Value, E> {
    // Reuse the existing path and envelope bounds before building the Pi input.
    text_input(r, root)?;
    let mut prompt = String::new();
    if !resumed && !r.history.is_empty() {
        prompt.push_str("Prior completed exchanges (conversation history)\n\n");
        for exchange in &r.history {
            prompt.push_str(&format!(
                "User\n{}\n\nAssistant\n{}\n\n",
                exchange.user, exchange.assistant
            ));
        }
        prompt.push_str("Current user message\n");
    } else if r.prompt.trim_start().starts_with(['/', '!', '@']) {
        // Pi RPC can execute built-in slash commands before it invokes the model.
        prompt.push_str("Current user message\n");
    }
    prompt.push_str(&r.prompt);
    Ok(json!([{"type":"text","text":r.instructions},{"type":"text","text":prompt}]))
}
pub(super) struct Ready {
    pub descriptor: AgentDescriptor,
    pub completion: Option<RunCompletion>,
}
pub(super) struct Input<'a> {
    pub capture: Option<(&'a str, &'static str)>,
    pub config: &'a AgentConfiguration,
    pub role: Option<super::roles::Route>,
    pub prompt: Value,
    pub tx: &'a mpsc::Sender<RunEvent>,
}

impl Input<'_> {
    pub(super) async fn record(&self, root: &Path, input: &Value, model: Option<&str>) {
        if let Some((operation, purpose)) = self.capture {
            let instructions = if purpose == "worker" {
                None
            } else {
                self.prompt[0]["text"].as_str()
            };
            crate::db::conversation_context::input(
                root,
                operation,
                purpose,
                self.config,
                model,
                instructions,
                input,
            )
            .await;
        }
    }
}

impl Input<'_> {
    /// Store the actual user-channel payload, never the thread/open frame, auth or fresh grants.
    /// Callers must withhold the entire capture for operations carrying private notifications.
    #[allow(
        clippy::too_many_arguments,
        reason = "Shared cross-provider continuity capture contract"
    )]
    pub(super) async fn record_continuity(
        &self,
        root: &Path,
        input: &Value,
        model: Option<&str>,
        instructions: Option<&str>,
        delivery: crate::plan::native::InstructionDelivery,
        refresh_reason: Option<&str>,
        session_transition: &str,
    ) {
        use crate::db::conversation_context::{self, Delivery};
        let Some((
            operation,
            purpose @ ("captain" | "leader" | "onboarding" | "verify" | "subagent" | "assessment"),
        )) = self.capture
        else {
            return;
        };
        let transition = match session_transition {
            "started" => "started",
            "continued" => "continued",
            "replacement" => "replacement",
            _ => return,
        };
        let reason = match (delivery == crate::plan::native::InstructionDelivery::FallbackRefresh)
            .then_some(refresh_reason)
            .flatten()
        {
            Some("instructions_changed") => Some("instructions_changed"),
            Some("compaction_event") => Some("compaction_event"),
            Some("context_drop") => Some("context_drop"),
            _ => None,
        };
        conversation_context::capture(
            root,
            operation,
            purpose,
            self.config,
            model,
            instructions,
            input,
            Some(Delivery {
                kind: delivery.as_str(),
                refresh_reason: reason,
                transition,
            }),
        )
        .await;
    }
}

impl Input<'_> {
    pub(super) fn trace(
        &self,
        root: &Path,
        grant: Option<&super::toolkits::Grant>,
    ) -> Option<crate::db::conversation_context::raw::AdapterTrace> {
        let (id, _) = self.capture?;
        if grant.is_some_and(|g| g.private_instructions()) {
            return None;
        }
        let trace =
            crate::db::conversation_context::raw::Trace::new(root, id, &self.config.agent_id)?;
        if let Some(slot) = grant.and_then(|g| g.raw_slot()) {
            let _ = slot.set(trace.clone());
        }
        Some(crate::db::conversation_context::raw::AdapterTrace(trace))
    }
}
