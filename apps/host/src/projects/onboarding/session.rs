//! Logical conversation, native material, and provider dispatch are separate identities.
use super::*;
use crate::plan::{
    continuity,
    native::{ContinuityState, InstructionDelivery, SessionPosition},
};
use sha2::{Digest, Sha256};

pub(super) fn rev(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn history(s: &Session) -> Vec<ContextExchange> {
    // Whole completed pairs only. Never turn a streamed partial into a model decision.
    let mut used = 0;
    let mut pairs = Vec::new();
    for e in s.history.iter().rev().filter(|e| e.completed == Some(true)) {
        let n = e.user.len().saturating_add(e.assistant.len());
        if n > 65536 - used || pairs.len() == 32768 {
            break;
        }
        used += n;
        pairs.push(ContextExchange {
            user: e.user.clone(),
            assistant: e.assistant.clone(),
        });
    }
    pairs.reverse();
    pairs
}

pub(super) struct Prepared {
    pub(super) plan: NativePlan,
    pub(super) position: SessionPosition,
    previous: Option<SessionPosition>,
    state: ContinuityState,
    context: String,
    native_channel: bool,
    catalog: Option<String>,
}

impl Prepared {
    pub(super) fn new(
        s: &Session,
        mission: Uuid,
        selection: &AgentSelection,
        authority: Value,
        mut context: Value,
        continuation: bool,
    ) -> Result<Self> {
        let last = s.history.iter().rev().find(|e| e.completed == Some(true));
        let boundary = last.and_then(|e| e.turn_id.as_deref()).unwrap_or("");
        // Large or heavily escaped filenames/skill lists must not force an
        // unbounded turn or make the picker unusable. Keep pins and a change
        // indicator; names can be discovered through the current scoped grant.
        let mut snapshot = serde_json::to_string(&context)?;
        let revision = rev(snapshot.as_bytes());
        if snapshot.len() > 32 * 1024 {
            context["main_checkout"]["dirty_entries"] = json!([]);
            context["draft_workflow_skills"] = Value::Null;
            context["confirmed_workflow"] = Value::Null;
            context["context_truncated"] = json!(true);
            snapshot = serde_json::to_string(&context)?;
            if snapshot.len() > 32 * 1024 {
                snapshot = json!({"context_truncated":true,"evidence_only":true,
                    "revision": revision,"notice":"Inspect current project state through Code Mode."}).to_string();
            }
        }
        let pos = SessionPosition {
            role: "onboarding".into(),
            conversation_id: mission.to_string(),
            authority_revision: rev(&serde_json::to_vec(&authority)?),
            instructions_revision: String::new(), // finalized from the actual rendered catalog
            context_revision: revision,
            covered_exchange: boundary.into(),
        };
        let cp = if selection.configuration.agent_id == "pi" {
            s.pi_checkpoint.as_ref()
        } else {
            s.native_checkpoint.as_ref()
        };
        let previous = cp.filter(|cp| {
            cp.selection == *selection
                && !boundary.is_empty()
                && last.and_then(|e| e.selection.as_ref()) == Some(selection)
                && s.position.as_ref().is_some_and(|p| {
                    p.role == pos.role
                        && p.conversation_id == pos.conversation_id
                        && p.authority_revision == pos.authority_revision
                        && p.covered_exchange == boundary
                })
        });
        Ok(Self {
            plan: NativePlan {
                previous: previous.cloned().map(Arc::new),
                required_onboarding_identity: if continuation {
                    s.recovery.as_ref().and_then(|e| e.witness.clone())
                } else {
                    None
                },
                ..NativePlan::default()
            },
            position: pos,
            previous: previous.and(s.position.clone()),
            state: previous.map_or_else(ContinuityState::default, |_| s.continuity.clone()),
            native_channel: selection.configuration.agent_id != "mistral-vibe",
            context: snapshot,
            catalog: s.catalog_revision.clone(),
        })
    }

    pub(super) fn configure(&mut self, instructions: &str, descriptor: &str) {
        let current_catalog = rev(descriptor.as_bytes());
        if self.catalog.as_ref() != Some(&current_catalog) {
            self.previous = None;
            self.plan.previous = None;
            self.state = ContinuityState::default();
        }
        self.catalog = Some(current_catalog);
        self.position.instructions_revision = rev(instructions.as_bytes());
        let prev = self.previous.as_ref();
        let delivery = continuity::delivery(prev, &self.position, &self.state, self.native_channel);
        self.plan.delivery = Some(delivery);
        self.plan.refresh_reason = (delivery == InstructionDelivery::FallbackRefresh).then(|| {
            if prev.is_some_and(|p| p.instructions_revision != self.position.instructions_revision)
            {
                "instructions_changed".into()
            } else {
                self.state
                    .refresh_reason
                    .clone()
                    .unwrap_or_else(|| "instructions_changed".into())
            }
        });
        if prev.is_none_or(|p| p.context_revision != self.position.context_revision) {
            self.plan.turn_context = Some(self.context.clone());
        }
    }

    pub(super) fn commit(mut self, s: &mut Session) {
        let cp = self.plan.completed.get();
        let last = s.history.last();
        if let (Some(cp), Some(e), Some(delivery)) = (cp, last, self.plan.delivery)
            && e.completed == Some(true)
            && e.selection.as_ref() == Some(&cp.selection)
            && let Some(id) = &e.turn_id
        {
            self.position.covered_exchange = id.clone();
            let observed = self.plan.observation.get().cloned().unwrap_or_default();
            s.continuity = continuity::next_state(&self.state, &observed, delivery);
            s.position = Some(self.position);
            s.catalog_revision = self.catalog;
            // Pi retains its Wave 1 key so the recovery seal verifies the exact
            // checkpoint bytes. Do not duplicate a large provider transcript.
            if cp.selection.configuration.agent_id == "pi" {
                s.pi_checkpoint = Some(cp.clone());
                s.native_checkpoint = None;
            } else {
                s.native_checkpoint = Some(cp.clone());
                s.pi_checkpoint = None;
            }
        } else {
            // Provider succeeded but did not attest checkpoint advancement.
            s.native_checkpoint = None;
            s.pi_checkpoint = None;
            s.position = None;
            s.continuity = ContinuityState::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_is_the_newest_whole_complete_suffix_not_partial_or_legacy_output() {
        let s: Session = serde_json::from_value(json!({
            "branch":"refs/heads/main","attempt":"n","state":"discussing",
            "history":[
                {"user":"old","assistant":"old","completed":true},
                {"user":"B","assistant":"b".repeat(65532),"completed":true},
                {"user":"failed","assistant":"partial","completed":false},
                {"user":"legacy","assistant":"not attested"},
                {"user":"A","assistant":"ok","completed":true}
            ]
        }))
        .unwrap();
        let seed = history(&s);
        assert_eq!(seed.len(), 2);
        assert_eq!(seed[0].user, "B");
        assert_eq!(seed[1].assistant, "ok");
        assert_eq!(
            seed.iter()
                .map(|e| e.user.len() + e.assistant.len())
                .sum::<usize>(),
            65536
        );
    }
}
