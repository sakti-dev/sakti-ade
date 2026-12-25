//! A read-only reviewer and a scoped, proposal-only Leader. Both use an empty cwd,
//! purpose-specific instructions. Typed results alone are never a verdict.
use crate::builds::reference_delivery;
use sakti_runtime_contract::prompts;
use sakti_runtime_contract::prompts::handoffs;

use std::{
    future::Future,
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    pin::Pin,
    sync::{Arc, OnceLock},
};

use sakti_protocol::{AgentSelection, SpecificationRevision};
use sakti_runtime_contract::{
    DispatchState, RunErrorCode, RunEvent, RunFailure, RunPort, RunPurpose, RunRequest,
};
use sakti_scheduler::{Mission, Slice, SliceState, schedule};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::sync::{mpsc, watch};

use super::{
    Service, SnapshotGrant, SnapshotRead, check,
    git::{Attachment, Pins},
    id,
    snapshot_read::{self, VerdictCapture, VerdictGrant},
    stopped,
    store::{self, Member, Snapshot},
};
use crate::lifecycle_contract::{
    BuildKey, ReviewFinding, ReviewInput, ReviewVerdict, SliceDeclaration,
};

const LIMIT: usize = 32 * 1024;
type Events = mpsc::Sender<RunEvent>;
type Stop = watch::Receiver<bool>;
type Invocation<T> = Pin<Box<dyn Future<Output = Result<T, RunFailure>> + Send>>;
type Port<R, T> = Arc<dyn Fn(R, Events, Stop) -> Invocation<T> + Send + Sync>;
pub(crate) type ReviewPort = Port<ReviewRequest, ReviewVerdict>;
pub(crate) type ReworkPort = Port<ReworkRequest, RepairDecision>;

/// One typed outcome for a rework turn. The Leader must choose exactly one, and
/// each choice has a different Host consequence.
#[derive(Clone)]
pub(crate) enum RepairDecision {
    /// Append new in-scope repair Work Slices. Their results are integrated and
    /// re-verified before any later verdict; no Build approval is required.
    Graph(Vec<SliceDeclaration>),
    /// The exact recorded evidence cannot confirm or reject the finding. Record
    /// the request and change nothing else: no graph, round, budget or Worktree.
    Evidence { summary: String },
    /// The finding needs a change to approved scope or acceptance criteria.
    ScopeHold,
}

#[derive(Serialize)]
pub(crate) struct ReviewRequest {
    pub run_id: String,
    pub input: ReviewInput,
    pub specification: SpecificationRevision,
    pub evidence: Vec<Attachment>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<reference_delivery::ResolvedReference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    check_receipt: Option<check::Receipt>,
    #[serde(skip)]
    pub reviewer: AgentSelection,
    // Sent as the bounded user message, never concatenated into instructions.
    #[serde(skip)]
    pub follow_up: Option<String>,
    // Host-only transport wiring, never part of the evidence or public input.
    #[serde(skip)]
    snapshot: Option<(SnapshotGrant, SnapshotRead)>,
    #[serde(skip)]
    verdict: Option<(VerdictGrant, SnapshotRead)>,
    #[serde(skip)]
    codemode: Option<(RunPort, VerdictCapture)>,
}

#[derive(Serialize)]
pub(crate) struct ReworkRequest {
    pub run_id: String,
    pub build: BuildKey,
    #[serde(skip)]
    pub leader: AgentSelection,
    pub findings: Vec<ReviewFinding>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub previous_repair_objectives: Vec<(String, String)>,
    pub direction: Option<String>,
    pub accepted: Vec<SliceDeclaration>,
    pub input: ReviewInput,
    pub specification: SpecificationRevision,
}

#[derive(Clone)]
pub(crate) struct Ports {
    pub review: super::ReviewPort,
    pub rework: super::ReworkPort,
    pub(super) snapshot: Option<SnapshotGrant>,
    pub(super) verdict: Option<VerdictGrant>,
    pub(super) repair_tools: bool,
    pub(super) codemode: Option<crate::harnesses::Harnesses>,
}

/// Staging slots for one rework turn. A turn may append repair slices, report a
/// scope hold, or ask for missing evidence. Two staged outcomes are ambiguous.
#[derive(Clone, Default)]
pub(crate) struct Capture {
    slices: Arc<OnceLock<Option<Vec<SliceDeclaration>>>>,
    evidence: Arc<OnceLock<String>>,
}

impl Capture {
    #[cfg(test)]
    pub(crate) fn from_legacy(slices: Arc<OnceLock<Option<Vec<SliceDeclaration>>>>) -> Self {
        Self {
            slices,
            evidence: Arc::default(),
        }
    }

    /// Stage the typed repair graph. `None` records an explicit scope hold.
    pub(crate) fn set(&self, value: Option<Vec<SliceDeclaration>>) -> Result<(), &'static str> {
        self.slices.set(value).map_err(|_| "gate_already_used")
    }

    /// Stage a request for missing evidence instead of a repair.
    pub(crate) fn set_evidence(&self, summary: String) -> Result<(), &'static str> {
        if !valid_evidence(&summary) {
            return Err("invalid_evidence_request");
        }
        self.evidence.set(summary).map_err(|_| "gate_already_used")
    }

    fn get(&self) -> Option<&Option<Vec<SliceDeclaration>>> {
        self.slices.get()
    }

    fn evidence(&self) -> Option<&String> {
        self.evidence.get()
    }
}

type Validate = Arc<dyn Fn(&[SliceDeclaration]) -> bool + Send + Sync>;
type Enable = Arc<dyn Fn(&ReworkRequest, Validate) -> (RunPort, Capture) + Send + Sync>;

fn failure(code: RunErrorCode, dispatch: DispatchState) -> RunFailure {
    RunFailure { code, dispatch }
}

pub(super) fn parse<T: DeserializeOwned + Serialize>(text: &str) -> Option<T> {
    if text.is_empty() || text.len() > LIMIT {
        return None;
    }
    let typed: T = serde_json::from_str(text).ok()?;
    // Reject positional structs, duplicate/extra keys and coerced JSON.
    (serde_json::to_value(&typed).ok()? == serde_json::from_str::<Value>(text).ok()?)
        .then_some(typed)
}

fn verdict_footer(selection: &AgentSelection) -> Option<&'static str> {
    let config = &selection.configuration;
    // Kei appends attribution outside the model's JSON. Keep it in the
    // transcript and recognize only the exact footer for this provider.
    (config.agent_id == "pi"
        && config
            .model
            .as_deref()
            .is_some_and(|model| model.starts_with("kei/")))
    .then_some("\n\n— Kei Inference · @KeiInferenceBot")
}

impl Ports {
    pub(crate) fn with_codemode(mut self, host: crate::harnesses::Harnesses) -> Self {
        self.codemode = Some(host);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_snapshot_read(mut self, grant: SnapshotGrant) -> Self {
        self.snapshot = Some(grant);
        self
    }

    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "Standalone Verify services retain the structured-only port"
        )
    )]
    pub(crate) fn managed(root: PathBuf, harness: RunPort) -> Self {
        Self::scoped(root, harness, None)
    }

    pub(crate) fn scoped(root: PathBuf, harness: RunPort, enable: Option<Enable>) -> Self {
        let repair_tools = enable.is_some();
        let adapter = Adapter {
            root,
            harness,
            pending: None,
            verdict: None,
            conversation: None,
        };
        let reviewer = adapter.clone();
        Self {
            snapshot: None,
            verdict: None,
            codemode: None,
            repair_tools,
            review: Arc::new(move |request, output, stop| {
                let mut adapter = reviewer.clone();
                Box::pin(async move {
                    let prompt = serde_json::to_string(&request);
                    let tools = if let Some((port, receipt)) = request.codemode {
                        adapter.harness = port;
                        if super::native::supported(&request.reviewer) {
                            adapter.conversation = Some(request.input.review_id.clone());
                        }
                        adapter.verdict = Some(receipt);
                        prompts::VerifyTools::CodeMode
                    } else if let Some((grant, read)) = request.verdict {
                        let receipt = VerdictCapture::default();
                        adapter.harness =
                            grant(&request.run_id, &request.reviewer, read, receipt.clone());
                        adapter.verdict = Some(receipt);
                        prompts::VerifyTools::PinnedReaderAndVerdict
                    } else if let Some((grant, read)) = request.snapshot {
                        adapter.harness = grant(&request.run_id, &request.reviewer, read);
                        prompts::VerifyTools::PinnedReader
                    } else {
                        prompts::VerifyTools::EvidenceOnly
                    };
                    let skills = crate::projects::workflow_skills::load(
                        &adapter.root,
                        request
                            .input
                            .projects
                            .iter()
                            .map(|p| p.project_id.clone())
                            .collect(),
                        crate::projects::workflow_skills::Role::Verify,
                    )
                    .await;
                    let skills = match skills {
                        Ok(skills) => skills,
                        Err(message) => {
                            let _ = output.send(RunEvent::TextDelta(message)).await;
                            return Err(failure(
                                RunErrorCode::UnsupportedConfiguration,
                                DispatchState::NotDispatched,
                            ));
                        }
                    };
                    let purpose =
                        prompts::verify_candidate(tools, request.follow_up.is_some(), &skills);
                    adapter
                        .invoke(
                            request.run_id,
                            request.reviewer,
                            RunPurpose::Verify,
                            &purpose,
                            prompt,
                            request.follow_up,
                            output,
                            stop,
                        )
                        .await
                })
            }),
            rework: Arc::new(move |request, output, stop| {
                let mut adapter = adapter.clone();
                if let Some(bind) = &enable {
                    let old = request.accepted.clone();
                    let projects = request.input.projects.clone();
                    let valid: Validate = Arc::new(move |extra| {
                        let Ok(raw) = serde_json::to_string(extra) else {
                            return false;
                        };
                        safe(&raw)
                            && valid_graph(&old, extra, |id| {
                                projects
                                    .iter()
                                    .any(|p| p.project_id == id && p.merged_commit.is_none())
                            })
                    });
                    let (harness, pending) = bind(&request, valid);
                    adapter.harness = harness;
                    adapter.pending = Some(pending);
                }
                Box::pin(async move {
                    let prompt = serde_json::to_string(&request);
                    let pending = adapter.pending.clone();
                    let purpose = prompts::leader_rework_turn();
                    let result = adapter
                        .invoke(
                            request.run_id,
                            request.leader,
                            RunPurpose::Proposal,
                            &purpose,
                            prompt,
                            None,
                            output,
                            stop,
                        )
                        .await;
                    // A graph and an evidence request staged in the same turn
                    // are ambiguous, so neither is accepted.
                    let evidence = pending
                        .as_ref()
                        .and_then(|receipt| receipt.evidence())
                        .cloned();
                    let staged = pending.as_ref().and_then(|receipt| receipt.get());
                    if evidence.is_some() && result.is_ok() {
                        return Err(failure(RunErrorCode::Protocol, DispatchState::Dispatched));
                    }
                    match result {
                        Ok(slices) => Ok(RepairDecision::Graph(slices)),
                        Err(error) if error.code != RunErrorCode::Protocol => Err(error),
                        Err(error) => match (staged, evidence) {
                            (Some(None), None) => Ok(RepairDecision::ScopeHold),
                            (None, Some(summary)) => Ok(RepairDecision::Evidence { summary }),
                            // An invalid graph, a hold with evidence, or no
                            // staged outcome at all.
                            _ => Err(error),
                        },
                    }
                })
            }),
        }
    }
}

#[derive(Clone)]
struct Adapter {
    root: PathBuf,
    harness: RunPort,
    pending: Option<Capture>,
    verdict: Option<VerdictCapture>,
    conversation: Option<String>,
}

impl Adapter {
    #[allow(
        clippy::too_many_arguments,
        reason = "Verify and rework carry separate role and input constraints"
    )]
    async fn invoke<T: DeserializeOwned + Serialize>(
        self,
        attempt_id: String,
        selection: AgentSelection,
        role: RunPurpose,
        purpose: &str,
        data: serde_json::Result<String>,
        follow_up: Option<String>,
        output: Events,
        stop: Stop,
    ) -> Result<T, RunFailure> {
        let invalid = || failure(RunErrorCode::Protocol, DispatchState::NotDispatched);
        let data = data.map_err(|_| invalid())?;
        let instructions = if self.conversation.is_some() {
            // Frozen evidence is supplied as turn_context on first dispatch
            // (and after exact changes), not repeated in a standing prompt.
            purpose.to_owned()
        } else {
            format!("{purpose}\nHost context (JSON): {data}")
        };
        if instructions.len() > 128 * 1024 || !id(&attempt_id) {
            return Err(invalid());
        }
        let cwd = if let Some(rid) = &self.conversation {
            if !id(rid) {
                return Err(invalid());
            }
            let dir = self.root.join(format!("verify-session-{rid}"));
            match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(_) => return Err(invalid()),
            }
            crate::harnesses::roles::private_empty(&dir).map_err(|_| invalid())?;
            dir
        } else {
            let dir = self.root.join(format!("verify-{attempt_id}"));
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&dir)
                .map_err(|_| invalid())?;
            dir
        };
        let footer = verdict_footer(&selection);
        let request = RunRequest {
            attempt_id,
            selection,
            data_dir: self.root,
            cwd: cwd.clone(),
            purpose: role,
            instructions,
            history: Vec::new(),
            prompt: if self.verdict.is_some() {
                follow_up.unwrap_or_else(|| prompts::verify_kickoff().into())
            } else if self.pending.is_some() {
                handoffs::REWORK_KICKOFF.into()
            } else {
                follow_up.unwrap_or_else(|| handoffs::VERIFY_STRUCTURED_JSON.into())
            },
        };
        let (tx, mut rx) = mpsc::channel(8);
        let producer = (self.harness)(request, tx, stop);
        let forward = async {
            let mut text = String::new();
            let mut over = false;
            while let Some(RunEvent::TextDelta(delta)) = rx.recv().await {
                if !over && text.len().saturating_add(delta.len()) <= LIMIT {
                    text.push_str(&delta);
                } else {
                    over = true;
                }
                let _ = output.send(RunEvent::TextDelta(delta)).await;
            }
            (text, over)
        };
        let (status, (text, over)) = tokio::join!(producer, forward);
        if self.conversation.is_none() {
            let _ = std::fs::remove_dir(cwd);
        }
        let payload = footer
            .and_then(|footer| text.strip_suffix(footer))
            .unwrap_or(&text);
        if let Some(pending) = &self.pending {
            status?;
            if over {
                return Err(failure(
                    RunErrorCode::ReplyTooLarge,
                    DispatchState::Dispatched,
                ));
            }
            return pending
                .get()
                .and_then(Option::as_ref)
                .and_then(|graph| serde_json::to_value(graph).ok())
                .and_then(|args| serde_json::from_value(args).ok())
                .ok_or_else(|| failure(RunErrorCode::Protocol, DispatchState::Dispatched));
        }
        status?;
        if over {
            return Err(failure(
                RunErrorCode::ReplyTooLarge,
                DispatchState::Dispatched,
            ));
        }
        if let Some(receipt) = self.verdict {
            return receipt
                .get()
                .and_then(|args| serde_json::from_value(args.clone()).ok())
                .ok_or_else(|| failure(RunErrorCode::Protocol, DispatchState::Dispatched));
        }
        if !cfg!(test) {
            return Err(failure(
                RunErrorCode::PolicyUnsupported,
                DispatchState::Dispatched,
            ));
        }
        parse(payload).ok_or_else(|| failure(RunErrorCode::Protocol, DispatchState::Dispatched))
    }
}

pub(super) fn valid_selection(s: &AgentSelection) -> bool {
    let c = &s.configuration;
    let valid =
        |v: &str, n| !v.trim().is_empty() && v.len() <= n && !v.chars().any(char::is_control);
    valid(&c.agent_id, 64)
        && c.agent_id.starts_with(|c: char| c.is_ascii_lowercase())
        && c.agent_id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && c.model.as_ref().is_none_or(|v| valid(v, 256))
        && s.profile_id.as_ref().is_none_or(|v| id(v))
        && c.options.len() <= 32
        && c.options.iter().all(|(k, v)| valid(k, 64) && valid(v, 256))
}

// Runtime diagnostics are never public. Reject path/credential-like content even
// if it appears split across deltas or escaped in the final typed response.
pub(super) use super::evidence::safe_text as evidence_safe;

pub(super) fn safe(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    evidence_safe(text)
        && ![
            "\"token\"",
            "\"password\"",
            "\"secret\"",
            "\"api_key\"",
            "sk-live-",
            "sk-test-",
        ]
        .iter()
        .any(|s| lower.contains(*s))
        && !text.contains(":\\")
        && !text.contains("\\u")
        && !text.contains("\\/")
        && !text
            .split(|c: char| c.is_whitespace() || "\"'=(:[{,".contains(c))
            .any(|token| {
                (token.starts_with('/') && token != "/")
                    || token.starts_with("~/")
                    || token.contains("://")
            })
}

/// An evidence request is Host-visible prose, never a path or a credential.
pub(super) fn valid_evidence(summary: &str) -> bool {
    !summary.trim().is_empty() && summary.len() <= 2048 && safe(summary)
}

pub(super) fn extend(
    previous: &mut Vec<SliceDeclaration>,
    extra: Vec<SliceDeclaration>,
    members: &[Member],
    new: bool,
) -> bool {
    if !valid_graph(previous, &extra, |id| {
        members
            .iter()
            .any(|p| p.id == id && (!new || p.merged.is_none()))
    }) {
        return false;
    }
    previous.extend(extra);
    true
}

fn valid_graph(
    previous: &[SliceDeclaration],
    extra: &[SliceDeclaration],
    allowed: impl Fn(&str) -> bool,
) -> bool {
    if !(1..=64).contains(&extra.len())
        || serde_json::to_vec(&extra).map_or(true, |data| data.len() > LIMIT)
        || extra.iter().any(|d| {
            !(1..=64).contains(&d.id.len())
                || !d
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                || d.title.trim().is_empty()
                || d.title.len() > 128
                || d.objective.trim().is_empty()
                || d.objective.len() > 2048
                || d.depends_on.len() > 32
                || d.worker
                    .as_ref()
                    .is_some_and(|w| !crate::lifecycle_contract::valid_worker(w))
                || !allowed(&d.project_id)
        })
    {
        return false;
    }
    let mission = Mission {
        id: "verify".into(),
        slices: previous
            .iter()
            .chain(extra)
            .map(|d| Slice {
                id: d.id.clone(),
                dependencies: d.depends_on.clone(),
                state: SliceState::Pending,
            })
            .collect(),
    };
    schedule(&[mission], 0, None).is_ok()
}

pub(super) fn valid(v: &ReviewVerdict, input: &ReviewInput) -> bool {
    let ok = |s: &str| !s.trim().is_empty() && safe(s);
    match v {
        ReviewVerdict::Passed { summary } => ok(summary),
        ReviewVerdict::Findings { findings } => {
            !findings.is_empty()
                && findings.iter().all(|f| {
                    ok(&f.summary)
                        && ok(&f.evidence)
                        && input.projects.iter().any(|p| p.project_id == f.project_id)
                })
        }
    }
}

// The live fixture reports only closed labels, never the transcript.
#[cfg(test)]
pub(super) fn verdict_shape(selection: &AgentSelection, text: &str) -> &'static str {
    let body = verdict_footer(selection).and_then(|footer| text.strip_suffix(footer));
    let payload = body.unwrap_or(text);
    if text.is_empty() {
        "empty"
    } else if text.len() > LIMIT {
        "over_limit"
    } else if payload.trim_start().starts_with("```") {
        "markdown_fenced"
    } else if serde_json::from_str::<Value>(payload).is_err() {
        "non_json"
    } else if parse::<ReviewVerdict>(payload).is_none() {
        "unexpected_json"
    } else if body.is_some() {
        "verdict_with_kei_attribution"
    } else {
        "verdict_json"
    }
}

pub(super) enum Outcome {
    Verdict(ReviewVerdict, Option<check::Receipt>),
    Graph(Vec<SliceDeclaration>),
    Evidence(String),
    Failure(&'static str, bool),
}

fn failed(error: RunFailure) -> Outcome {
    use RunErrorCode as E;
    let code = match error.code {
        E::Unavailable | E::StartupBusy => "harness_unavailable",
        E::IndexUnavailable => "index_unavailable",
        E::AuthRequired => "harness_auth_required",
        E::UnsupportedConfiguration => "unsupported_configuration",
        E::PolicyUnsupported => "policy_unsupported",
        E::Protocol => "invalid_response",
        E::ProviderFailed | E::SubscriptionInactive => "provider_failed",
        E::Timeout => "harness_timeout",
        E::ReplyTooLarge => "reply_too_large",
        E::Cancelled => "cancelled",
    };
    Outcome::Failure(code, error.dispatch == DispatchState::Dispatched)
}

pub(super) async fn execute(service: &Service, s: &Snapshot, pins: Pins, stop: &Stop) -> Outcome {
    let (Some(run), Some(l)) = (&s.run, &s.ledger) else {
        return Outcome::Failure("stale_state", false);
    };
    if stopped(stop) {
        return Outcome::Failure("host_interrupted", false);
    }
    let (tx, mut rx) = mpsc::channel(16);
    let (cancel, token) = watch::channel(false);
    let reviewer = run.reviewer.as_ref().unwrap_or(&l.leader);
    let review = if run.leader {
        None
    } else {
        if pins.input.build != l.key || !s.matches(&pins) {
            return Outcome::Failure("stale_state", false);
        }
        // Resolve on the blocking DB boundary, after claim and before even
        // invoking a custom ReviewPort. The proposal-only Leader has no use
        // for this evidence. Never copy it into the public ReviewInput.
        let mut request = super::ReviewRequest {
            run_id: run.id.clone(),
            input: pins.input.clone(),
            reviewer: reviewer.clone(),
            follow_up: run.follow_up.as_ref().map(|q| q.text.clone()),
            specification: l.spec.clone(),
            evidence: pins.evidence,
            references: Vec::new(),
            check_receipt: None,
            snapshot: None,
            verdict: None,
            codemode: None,
        };
        let prepared = service
            .read(async move |db| {
                request.references = reference_delivery::approved_sqlx(
                    db,
                    &request.input.build.build_id,
                    &request.specification,
                    None,
                )
                .await?;
                // Preserve git::inspect's combined evidence budget as well as
                // the adapter's final 128 KiB framed instructions check.
                if !request.references.is_empty() {
                    let evidence = (
                        &request.input,
                        &request.specification,
                        &request.evidence,
                        &request.references,
                    );
                    if serde_json::to_vec(&evidence)?.len() > 124 * 1024 {
                        return Err(super::Fault("evidence_incomplete"));
                    }
                }
                Ok(request)
            })
            .await;
        if stopped(stop) {
            return Outcome::Failure("host_interrupted", false);
        }
        let Ok(mut request) = prepared else {
            return Outcome::Failure("evidence_incomplete", false);
        };
        if let Some(check) = &request.specification.content.verification_check {
            let ([member], [pin]) = (l.members.as_slice(), request.input.projects.as_slice())
            else {
                return Outcome::Failure("verification_check_unavailable", false);
            };
            let snapshot = if check.source.is_pinned_base() {
                None
            } else {
                let build = request.input.build.build_id.clone();
                let project = member.id.clone();
                let specification = request.specification.clone();
                match service
                    .read(async move |db| {
                        crate::builds::git::approved_check_snapshot(
                            db,
                            &build,
                            &project,
                            &specification,
                        )
                        .await
                        .map_err(super::Fault)
                    })
                    .await
                {
                    Ok(Some(snapshot)) => Some(snapshot),
                    _ => return Outcome::Failure("verification_check_unavailable", false),
                }
            };
            if let Some(question) = &run.follow_up {
                // The original script has already run. Never resubmit it as
                // a side effect of a message or invent a successful receipt.
                let Some(receipt) = &question.receipt else {
                    return Outcome::Failure("verification_check_unavailable", false);
                };
                if !receipt.passed_for(check, snapshot.as_ref(), member, pin) {
                    return Outcome::Failure("verification_check_unavailable", false);
                }
                request.check_receipt = Some(receipt.clone());
            } else if run.logical_root.is_some() {
                // Never execute an approved script twice to recover a lost
                // provider turn. Its already completed exact receipt is required.
                let op = run.id.clone();
                match service
                    .read(async move |db| super::native::prior_check_sqlx(db, &op).await)
                    .await
                {
                    Ok(Some(receipt))
                        if receipt.passed_for(check, snapshot.as_ref(), member, pin) =>
                    {
                        request.check_receipt = Some(receipt);
                    }
                    _ => return Outcome::Failure("verification_check_unavailable", false),
                }
            } else {
                match check::run(&service.root, check, snapshot.as_ref(), member, pin, stop).await {
                    Ok(receipt) => request.check_receipt = Some(receipt),
                    Err(code) => return Outcome::Failure(code, false),
                }
            }
        }
        if (request.check_receipt.is_some() || run.follow_up.is_some())
            && (stopped(stop)
                || !service
                    .snapshot(&s.mission)
                    .await
                    .is_ok_and(|now| now.as_ref() == Some(s)))
        {
            return Outcome::Failure("stale_state", false);
        }
        if let Some(finding) = request
            .check_receipt
            .as_ref()
            .and_then(check::Receipt::finding)
        {
            return Outcome::Verdict(
                ReviewVerdict::Findings {
                    findings: vec![finding],
                },
                request.check_receipt,
            );
        }
        Some(request)
    };
    let previous_repair_objectives = if run.leader {
        let snapshot = s.clone();
        match service
            .read(async move |db| store::repair_history_sqlx(db, &snapshot).await)
            .await
        {
            Ok(history) => history,
            Err(_) => return Outcome::Failure("store_unavailable", false),
        }
    } else {
        Vec::new()
    };
    let producer = async {
        if let Some(mut request) = review {
            // Only a claimed, independently reviewed attempt gets this lease.
            // No authority reaches the Leader or a subsequent retry.
            let lease = if let Some(host) = &service.ports.codemode {
                let capture = VerdictCapture::default();
                let context =
                    super::native::context(&request, run.follow_up.as_ref().map(|q| &q.prior))
                        .map_err(|_| {
                            failure(RunErrorCode::ReplyTooLarge, DispatchState::NotDispatched)
                        })?;
                let port = super::codemode::build_verify_codemode_port(
                    host,
                    service,
                    s,
                    request.input.clone(),
                    reviewer.clone(),
                    cancel.subscribe(),
                    capture.clone(),
                    context,
                    request.check_receipt.clone(),
                )
                .await
                .map_err(|_| {
                    failure(
                        RunErrorCode::PolicyUnsupported,
                        DispatchState::NotDispatched,
                    )
                })?;
                request.codemode = Some((port, capture));
                None
            } else if let Some(grant) = &service.ports.verdict {
                let (lease, read) = snapshot_read::bind(service, s, &cancel);
                request.verdict = Some((grant.clone(), read));
                Some(lease)
            } else {
                service.ports.snapshot.as_ref().map(|grant| {
                    let (lease, read) = snapshot_read::bind(service, s, &cancel);
                    request.snapshot = Some((grant.clone(), read));
                    lease
                })
            };
            let receipt = request.check_receipt.clone();
            let result = (service.ports.review)(request, tx, token).await;
            let complete = lease.is_none_or(snapshot_read::Lease::finish);
            result.map(|verdict| {
                if complete {
                    Outcome::Verdict(verdict, receipt)
                } else {
                    Outcome::Failure("evidence_incomplete", true)
                }
            })
        } else {
            let request = super::ReworkRequest {
                run_id: run.id.clone(),
                build: l.key.clone(),
                leader: l.leader.clone(),
                findings: s.findings(),
                previous_repair_objectives,
                direction: run.direction.clone(),
                accepted: l.graph.clone(),
                input: pins.input.clone(),
                specification: l.spec.clone(),
            };
            (service.ports.rework)(request, tx, token)
                .await
                .map(|decision| match decision {
                    RepairDecision::Graph(graph) => Outcome::Graph(graph),
                    RepairDecision::Evidence { summary } => Outcome::Evidence(summary),
                    RepairDecision::ScopeHold => Outcome::Failure("scope_change_required", true),
                })
        }
    };
    let persist = async {
        let mut text = String::new();
        let mut error = None;
        while let Some(RunEvent::TextDelta(delta)) = rx.recv().await {
            if error.is_some() || delta.is_empty() {
                continue;
            }
            if text.len().saturating_add(delta.len()) > LIMIT {
                error = Some("reply_too_large");
            } else {
                text.push_str(&delta);
                let run_id = run.id.clone();
                if store::append(&service.root, &run_id, &delta).await.is_err() {
                    error = Some("store_unavailable");
                }
            }
            if error.is_some() {
                cancel.send_replace(true);
            }
        }
        (text, error)
    };
    let both = async { tokio::join!(producer, persist) };
    tokio::pin!(both);
    let mut shutdown = stop.clone();
    let interrupted = tokio::select! {
        biased;
        _ = shutdown.wait_for(|v| *v) => "host_interrupted",
        (result, (text, error)) = &mut both => {
            if let Some(reason) = error {
                return Outcome::Failure(reason, true);
            }
            let payload = verdict_footer(reviewer)
                .and_then(|footer| text.strip_suffix(footer))
                .unwrap_or(&text);
            return match result {
                Err(e) if cfg!(test) && run.leader && !service.ports.repair_tools && e.code==RunErrorCode::Protocol
                    && parse::<Value>(payload)==Some(serde_json::json!({"hold":"scope_change_required"}))
                    => Outcome::Failure("scope_change_required",true),
                Err(e) => failed(e),
                Ok(failure @ Outcome::Failure(_, _)) => failure,
                Ok(Outcome::Verdict(v, receipt)) if (service.ports.codemode.is_some() || service.ports.verdict.is_some() || (cfg!(test) && parse::<ReviewVerdict>(payload).as_ref() == Some(&v)))
                    && valid(&v, &pins.input) => Outcome::Verdict(v, receipt),
                Ok(Outcome::Graph(g)) if service.ports.repair_tools || (cfg!(test) && safe(&text) && parse::<Vec<SliceDeclaration>>(payload).as_ref() == Some(&g))
                    => Outcome::Graph(g),
                Ok(Outcome::Evidence(summary)) if run.leader
                    && (service.ports.repair_tools
                        || (cfg!(test) && safe(payload) && valid_evidence(&summary)))
                    => Outcome::Evidence(summary),
                _ => Outcome::Failure("invalid_response", true),
            };
        }
    };
    // The RunPort contract owns process termination/reaping. Never detach it
    // or discard its already-sent output on cancellation or deadline.
    cancel.send_replace(true);
    let _ = both.await;
    Outcome::Failure(interrupted, true)
}

#[cfg(test)]
mod capture_tests {
    use super::{Capture, valid_evidence};

    #[test]
    fn a_rework_turn_stages_one_outcome_at_a_time() {
        let capture = Capture::default();
        assert!(capture.get().is_none());
        assert!(capture.evidence().is_none());
        assert_eq!(capture.set(None), Ok(()));
        assert_eq!(capture.set(None), Err("gate_already_used"));
        assert!(capture.evidence().is_none());
    }

    #[test]
    fn an_evidence_request_shares_no_slice_slot() {
        let capture = Capture::default();
        assert_eq!(
            capture.set_evidence("need the pinned handler".into()),
            Ok(())
        );
        assert_eq!(
            capture.set_evidence("again".into()),
            Err("gate_already_used")
        );
        assert_eq!(
            capture.evidence().map(String::as_str),
            Some("need the pinned handler")
        );
        assert!(capture.get().is_none());
    }

    #[test]
    fn only_bounded_prose_is_an_evidence_request() {
        assert!(!valid_evidence(""));
        assert!(!valid_evidence("   "));
        assert!(!valid_evidence("/etc/passwd"));
        assert!(!valid_evidence(&"a".repeat(2049)));
        assert!(valid_evidence(&"a".repeat(2048)));
        assert!(valid_evidence("The api diff omits the changed handler."));
    }
}
