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

pub(super) fn main_context(branch: &str, head: &str, base: &str, dirty: &git::Changes) -> Value {
    json!({"branch": branch, "main_head": head, "draft_base": base, "dirty_count": dirty.entries.len()})
}

// Prompt evidence only: live authorization and recovery seals use the full Host state.
pub(super) fn prompt_context(
    s: &Session,
    project: &str,
    name: &str,
    main_checkout: Value,
    incomplete: usize,
) -> Value {
    let mut context = json!({
        "evidence_only": true, "project": project, "name": name,
        "main_checkout": main_checkout, "permission_mode": s.permission_mode,
    });
    if let Some((_, oid)) = &s.confirmed_dirty_commit {
        context["confirmed_main_commit"] = json!(oid);
    }
    if let Some(p) = &s.pending_dirty_commit {
        context["pending_dirty_proposal"] = json!(p.id);
    }
    if let Some(p) = &s.ready_payload {
        context["reviewed_draft"] = json!(p.diff.tree_oid);
    }
    if let Some(skills) = &s.draft_workflow_skills {
        context["draft_workflow_skills"] = json!(skills);
    }
    if let Some(workflow) = &s.workflow {
        // An explicit all-empty workflow has empty notes, but is not unset.
        context["confirmed_workflow"] = json!(workflow.notes());
    }
    if incomplete > 0 {
        context["unresolved_exchanges_omitted"] = json!(incomplete);
    }
    context
}

fn bounded_snapshot(mut context: Value) -> Result<String> {
    const LIMIT: usize = 32 * 1024;
    let mut snapshot = serde_json::to_string(&context)?;
    if snapshot.len() <= LIMIT {
        return Ok(snapshot);
    }
    context["context_truncated"] = json!(true);
    let fields = context.as_object_mut().ok_or(Error::Invalid)?;
    // Drop the largest optional values first; do not substitute JSON null.
    let mut optional: Vec<_> = [
        "confirmed_workflow",
        "draft_workflow_skills",
        "pending_dirty_proposal",
        "reviewed_draft",
        "confirmed_main_commit",
        "unresolved_exchanges_omitted",
    ]
    .into_iter()
    .filter_map(|key| fields.get(key).map(|v| (v.to_string().len(), key)))
    .collect();
    optional.sort_unstable_by(|a, b| b.cmp(a));
    for (_, key) in optional {
        fields.remove(key);
        snapshot = serde_json::to_string(fields)?;
        if snapshot.len() <= LIMIT {
            return Ok(snapshot);
        }
    }
    // Even the required fields may not fit in a malformed/oversized legacy row.
    Ok(json!({"context_truncated":true,"evidence_only":true,
        "revision":rev(&serde_json::to_vec(fields)?),
        "notice":"Inspect current project state through Code Mode."})
    .to_string())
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
        context: Value,
        continuation: bool,
    ) -> Result<Self> {
        let last = s.history.iter().rev().find(|e| e.completed == Some(true));
        let boundary = last.and_then(|e| e.turn_id.as_deref()).unwrap_or("");
        let snapshot = bounded_snapshot(context)?;
        let revision = rev(snapshot.as_bytes());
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
        self.plan.owner_saves_view = true;
        self.plan.prior_view = self.state.model_view.clone();
        self.plan.prior_native_prefix = self.state.native_prefix.clone();
        self.plan.refresh_view = self.state.model_refresh_pending;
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
            s.continuity = continuity::accepted_state(&self.state, &self.plan, delivery);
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
    fn transmitted_context_omits_absent_fields_but_keeps_explicit_empty_preferences() {
        let mut s: Session = serde_json::from_value(json!({
            "branch":"refs/heads/main","attempt":"n","state":"discussing"
        }))
        .unwrap();
        let main =
            json!({"branch":"refs/heads/main","main_head":"a","draft_base":"a","dirty_count":1});
        let before = prompt_context(&s, "project", "Name", main.clone(), 0);
        assert_eq!(before.as_object().unwrap().len(), 5);
        s.confirmed_dirty_commit = Some(("proposal".into(), "commit".into()));
        s.draft_workflow_skills = Some(Default::default());
        s.workflow = Some(serde_json::from_value(json!([[], [], [], []])).unwrap());
        let after = prompt_context(&s, "project", "Name", main, 2);
        assert_eq!(after["confirmed_main_commit"], "commit");
        assert_eq!(after["draft_workflow_skills"], json!([[], [], [], []]));
        assert_eq!(after["confirmed_workflow"], "");
        assert_eq!(after["unresolved_exchanges_omitted"], 2);
        assert!(after.get("pending_dirty_proposal").is_none());
        assert!(after.get("reviewed_draft").is_none());
    }

    #[test]
    fn same_count_different_paths_does_not_refresh_but_new_count_does() {
        let mut s: Session = serde_json::from_value(json!({
            "branch":"refs/heads/main","attempt":"n","state":"discussing"
        }))
        .unwrap();
        let first = |s: &Session| {
            let main = main_context(
                "refs/heads/main",
                "a",
                "a",
                s.dirty_checkout.as_ref().unwrap(),
            );
            prompt_context(s, "id", "Name", main, 0)
        };
        s.dirty_checkout = Some(git::Changes {
            token: "e1".into(),
            entries: vec!["?? old-name".into()],
            can_commit: true,
        });
        let snap = bounded_snapshot(first(&s)).unwrap();
        assert!(!snap.contains("old-name"));
        let initial = rev(snap.as_bytes());
        let changes = s.dirty_checkout.as_mut().unwrap();
        changes.entries[0] = "?? new-name".into();
        changes.token = "e2".into();
        assert_eq!(
            rev(bounded_snapshot(first(&s)).unwrap().as_bytes()),
            initial
        );
        s.dirty_checkout
            .as_mut()
            .unwrap()
            .entries
            .push("?? another".into());
        assert_ne!(
            rev(bounded_snapshot(first(&s)).unwrap().as_bytes()),
            initial
        );
    }

    #[test]
    fn context_limit_removes_unshown_values_and_revises_only_the_delivered_view() {
        let build = |v: &str| {
            json!({"evidence_only":true,"name":"Name",
            "confirmed_workflow":v.repeat(33000),"draft_workflow_skills":[[],[],[],[]]})
        };
        let snap = bounded_snapshot(build("a")).unwrap();
        let shown: Value = serde_json::from_str(&snap).unwrap();
        assert_eq!(shown["context_truncated"], true);
        assert!(shown.get("confirmed_workflow").is_none());
        assert_eq!(shown["draft_workflow_skills"], json!([[], [], [], []]));
        assert_eq!(snap, bounded_snapshot(build("b")).unwrap());
        let fallback = bounded_snapshot(json!({"name":"n".repeat(40000)})).unwrap();
        assert!(fallback.len() <= 32 * 1024);
        let shown: Value = serde_json::from_str(&fallback).unwrap();
        assert_eq!(shown["context_truncated"], true);
        assert!(shown["revision"].as_str().is_some());
    }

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
