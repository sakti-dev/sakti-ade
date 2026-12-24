//! Process-independent contract between durable Mission state and runtime adapters.

use sakti_protocol::AgentSelection;
use std::{future::Future, path::PathBuf, pin::Pin, sync::Arc};
use tokio::sync::{mpsc, watch};

pub mod prompts;

/// An exchange supplied by Host persistence; provider-local sessions are not authoritative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextExchange {
    /// Exact previously completed user message.
    pub user: String,
    /// Exact previously completed assistant reply.
    pub assistant: String,
}

/// Role turn purpose. The Host selects the workspace, evidence and tool grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunPurpose {
    /// Build Worker turn in a single assigned slice worktree via Code Mode.
    Worker,
    /// Global Plan answer.
    Plan,
    /// Structured Mission proposal preparation.
    Proposal,
    /// Interactive technical specification discussion.
    Specify,
    /// Project onboarding proposal or follow-up using Host-supplied evidence.
    Onboarding,
    /// A Host-owned child turn using its preset's read-only tools.
    Subagent,
    /// Structured technical specification draft.
    SpecificationDraft,
    /// Independent Verify reviewer, separate from Leader rework.
    Verify,
}

/// Invocation data owned by the Host, never accepted as executable user-supplied paths.
#[derive(Debug, Clone)]
pub struct RunRequest {
    /// Stable durable turn/attempt identity for dispatch correlation.
    pub attempt_id: String,
    /// Exact selected runtime/model/options snapshot.
    pub selection: AgentSelection,
    /// Private Host data root, including managed installations.
    pub data_dir: PathBuf,
    /// Host-selected isolated absolute working directory.
    pub cwd: PathBuf,
    /// Why this invocation runs.
    pub purpose: RunPurpose,
    /// Immutable instructions plus approved brief/spec/evidence, bounded by the Host.
    pub instructions: String,
    /// Completed whole exchanges in chronological order, bounded to 64 KiB.
    pub history: Vec<ContextExchange>,
    /// Exact current prompt, bounded by the caller.
    pub prompt: String,
}

/// Events for one invocation; the channel is bound to its durable attempt by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEvent {
    /// Assistant-visible UTF-8 text, excluding reasoning, private selection and diagnostics.
    TextDelta(String),
}

/// Whether a failed invocation might already have reached the provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchState {
    /// No session/prompt was sent; a bounded pre-dispatch retry may be safe.
    NotDispatched,
    /// Prompt was sent or dispatch cannot be disproved; never silently replay it.
    Dispatched,
}

/// Actionable errors without provider stderr, credentials, or private paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunErrorCode {
    /// The authorized source index could not be prepared before dispatch.
    IndexUnavailable,
    /// No supported executable/bridge is available.
    Unavailable,
    /// A temporary Host limit prevented any provider process from starting.
    StartupBusy,
    /// Provider requires user authentication.
    AuthRequired,
    /// The provider rejected the request because the subscription is inactive.
    SubscriptionInactive,
    /// Requested model/options are unsupported or were not applied exactly.
    UnsupportedConfiguration,
    /// Adapter cannot enforce the read-only/no-tools execution policy.
    PolicyUnsupported,
    /// Setup/frame/session protocol failure.
    Protocol,
    /// Provider reported a non-protocol runtime/turn execution failure.
    ProviderFailed,
    /// Setup, inactivity, or absolute deadline expired.
    Timeout,
    /// Visible output exceeded 32 KiB.
    ReplyTooLarge,
    /// Caller cancellation or Host shutdown; caller distinguishes their cause.
    Cancelled,
}

/// Failure includes dispatch evidence so durable controllers can avoid duplicate execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunFailure {
    /// Stable normalized reason.
    pub code: RunErrorCode,
    /// Prompt dispatch state when failure occurred.
    pub dispatch: DispatchState,
}

/// Successful end-of-turn metadata; all visible output was sent through the event channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunCompletion {
    /// Optional opaque provider identity, never a substitute for Host history.
    pub provider_session_id: Option<String>,
}

/// The adapter future must reap its process tree before it resolves, even on cancellation.
pub type RunFuture = Pin<Box<dyn Future<Output = Result<RunCompletion, RunFailure>> + Send>>;

/// Shared invocation seam; true cancellation means stop, not merely dropping a UI connection.
///
/// Enforce the selected role's access policy before dispatch. A role may offer
/// inspection tools and grant-backed Sakti tools. Never enable full access as
/// a fallback. Bound incoming frames and visible text (32 KiB).
/// All sends finish and all sender clones are released before the future resolves.
/// The consumer persists events while awaiting this future, then drains the channel
/// before committing its terminal state. Closing a Client is not cancellation.
pub type RunPort = Arc<
    dyn Fn(RunRequest, mpsc::Sender<RunEvent>, watch::Receiver<bool>) -> RunFuture + Send + Sync,
>;
