use sakti_protocol::AgentSelection;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Checkpoint {
    pub selection: AgentSelection,
    pub session_id: String,
    pub profile: String,
    pub binding_salt: String,
    // Legacy checkpoints checked the pinned adapter but did not stamp its
    // executable. Upgrade only after the next successful, authenticated load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_model: Option<String>,
    pub history: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vibe_session: Option<VibeSession>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct VibeSession {
    pub files: std::collections::BTreeMap<String, String>,
}

/// Salted identity only; never store raw model configuration or credentials.
#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct PiPreOffer {
    pub runtime: String,
    pub salt: String,
    pub profile: String,
}

#[derive(Clone, Default)]
pub(crate) struct NativePlan {
    // Set only after Pi and its bridge are stopped, before either a tool grant
    // or the prompt was offered. A pre-turn checkpoint is not this evidence.
    pub stopped_before_offer: Arc<OnceLock<PiPreOffer>>,
    pub required_onboarding_identity: Option<PiPreOffer>,
    pub previous: Option<Arc<Checkpoint>>,
    pub completed: Arc<OnceLock<Checkpoint>>,
    pub provider_error_detail: Arc<OnceLock<String>>,
    // The provider's complete visible final assistant message for this turn,
    // set only where the adapter can prove the message boundary and the turn
    // settled successfully. Progress narration, reasoning, an interrupted
    // partial, or a failed turn's prose never reaches this slot.
    pub final_message: Arc<OnceLock<String>>,
    pub delivery: Option<InstructionDelivery>,
    pub turn_context: Option<String>,
    /// Full current turn context for a fresh session chosen after preparing a resume.
    pub replacement_context: Option<String>,
    pub refresh_reason: Option<String>,
    pub observation: Arc<OnceLock<TurnObservation>>,
    pub owner_saves_view: bool,
    pub invalid_model_view: bool,
    pub prior_view: Option<ViewReceipt>,
    pub prior_native_prefix: Option<String>,
    pub native_prefix: Arc<OnceLock<String>>,
    pub refresh_view: bool,
    // Shared with the original role owner; publishing a plan is not acceptance.
    pub offered_view: Arc<OnceLock<TurnView>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct SessionPosition {
    pub role: String,
    pub conversation_id: String,
    pub authority_revision: String,
    pub instructions_revision: String,
    pub context_revision: String,
    pub covered_exchange: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct ContinuityState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_view: Option<ViewReceipt>,
    // Exactly the bounded first native prefix, never the provider's private
    // metadata, role evidence, transcript, handoffs or raw instructions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub model_refresh_pending: bool,
    pub refresh_pending: bool,
    pub refresh_reason: Option<String>,
    pub seen_compaction: Option<String>,
    pub usage: Option<UsageSample>,
}

fn is_false(flag: &bool) -> bool {
    !*flag
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct UsageSample {
    pub basis: String,
    pub occupied_tokens: u64,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TurnObservation {
    pub compaction_id: Option<String>,
    pub usage: Option<UsageSample>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstructionDelivery {
    Native,
    FallbackInitial,
    FallbackRefresh,
    Retained,
}

impl InstructionDelivery {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::FallbackInitial => "fallback_initial",
            Self::FallbackRefresh => "fallback_refresh",
            Self::Retained => "retained",
        }
    }
}

// Model-visible facts, never an authority, native identity or checkpoint seal.
// Persist only receipts; never serialize an entire catalog or context into the ledger.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct ViewReceipt {
    pub day: String,
    pub environment: Option<String>,
    pub tools: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
pub(crate) struct TurnView {
    pub receipt: ViewReceipt,
    pub environment: Option<String>,
    pub tools: std::collections::BTreeMap<String, String>,
}

impl TurnView {
    pub(crate) fn update(&self, prior: Option<&ViewReceipt>) -> Option<String> {
        // Never echo unbounded or malformed historical metadata as a removal.
        let prior = prior.filter(|p| {
            p.tools.len() <= 256
                && p.tools.keys().all(|k| {
                    !k.is_empty()
                        && k.len() <= 64
                        && k.bytes().all(|b| {
                            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.')
                        })
                })
        });
        let mut blocks = Vec::new();
        if prior.is_none_or(|p| p.day != self.receipt.day) {
            blocks.push(format!("Today's date: {} (UTC)", self.receipt.day));
        }
        if prior.is_none_or(|p| p.environment != self.receipt.environment) {
            if let Some(env) = &self.environment {
                blocks.push(env.clone());
            } else if prior.is_some_and(|p| p.environment.is_some()) {
                blocks.push("Previous Bash worktree choices no longer apply.".into());
            }
        }
        let mut lines = Vec::new();
        let mut bytes = 0usize;
        const CATALOG_LIMIT: usize = 24 * 1024;
        // Preserve *all* revoked names even when a large catalog uses the compact view.
        if let Some(old) = prior {
            for key in old.tools.keys().filter(|k| !self.tools.contains_key(*k)) {
                bytes += "Removed: ".len() + key.len() + 1;
                lines.push(format!("Removed: {key}"));
            }
        }
        for (name, line) in &self.tools {
            let label = match prior {
                None => "",
                Some(old) => match old.tools.get(name) {
                    None => "Added: ",
                    Some(was) if Some(was) != self.receipt.tools.get(name) => "Changed: ",
                    Some(_) => continue,
                },
            };
            bytes = bytes.saturating_add(label.len() + name.len() + line.len() + 8);
            if bytes > CATALOG_LIMIT {
                break;
            }
            lines.push(format!("{label}{name} — {line}"));
        }
        if bytes != 0 || prior.is_none() {
            let mut catalog = if prior.is_none() {
                "Current Code Mode catalog (replaces any earlier catalog):\n".to_owned()
            } else {
                "Code Mode catalog updated:\n".to_owned()
            };
            if bytes > CATALOG_LIMIT {
                // Bounded complete name set, never an ambiguous truncated delta.
                catalog = "Code Mode catalog replaced. Only these names remain callable (all others are removed):\n".into();
                catalog.push_str(
                    &self
                        .tools
                        .keys()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", "),
                );
            } else {
                catalog.push_str(&lines.join("\n"));
            }
            if self.tools.is_empty() {
                catalog.push_str("(none)");
            }
            catalog.push_str("\nUse api(\"tool_name\") for current signatures and examples.");
            blocks.push(catalog);
        }
        (!blocks.is_empty()).then(|| blocks.join("\n\n"))
    }
}

impl NativePlan {
    pub(crate) fn view_update(&self, resumed: bool) -> Option<String> {
        let current = self.offered_view.get()?;
        let prior = (resumed
            && !self.refresh_view
            && self.delivery != Some(InstructionDelivery::FallbackRefresh))
        .then_some(self.prior_view.as_ref())
        .flatten();
        current.update(prior)
    }

    // Pi reopens via --system-prompt and Codex reapplies developerInstructions.
    // Reapply the same native prefix, *not* another turn/history item. Later
    // context updates explicitly supersede only the changed parts.
    pub(crate) fn native_instructions(&self, standing: &str, resumed: bool) -> String {
        let Some(view) = self.offered_view.get() else {
            return standing.into();
        };
        let prior = resumed
            .then_some(self.prior_native_prefix.as_ref())
            .flatten()
            .filter(|s| self.prior_view.is_some() && s.len() <= 64 * 1024);
        let initial = self.native_prefix.get_or_init(|| {
            prior
                .cloned()
                .unwrap_or_else(|| view.update(None).unwrap_or_default())
        });
        format!(
            "{standing}\n\nInitial Host context for this session. Subsequent Host turn updates supersede the corresponding initial values; tool calls always use current Host authority.\n{initial}"
        )
    }

    pub(crate) fn with_turn_update(&self, resumed: bool) -> Option<String> {
        let context = if resumed {
            self.turn_context.as_deref()
        } else {
            self.replacement_context
                .as_deref()
                .or(self.turn_context.as_deref())
        };
        let mut blocks: Vec<&str> = context.into_iter().collect();
        let first_native = self.delivery == Some(InstructionDelivery::Native)
            && (!resumed || self.prior_view.is_none() || self.prior_native_prefix.is_none());
        let update = (!first_native).then(|| self.view_update(resumed)).flatten();
        blocks.extend(update.as_deref());
        (!blocks.is_empty()).then(|| blocks.join("\n\n"))
    }
}

// Worker adapters negotiate separately from NativePlan. All three normal Ready
// paths call WorkerRun::prompt_with_native inside the provider turn task.
#[derive(Clone)]
pub(crate) struct WorkerTurnUpdate {
    pub operation: String,
    pub restored: Arc<std::sync::atomic::AtomicBool>,
    pub delta: Option<String>,
}
tokio::task_local! { pub(crate) static WORKER_TURN_UPDATE: WorkerTurnUpdate; }
