//! Scheduling policy only. The caller has already verified native identity,
//! checkpoint coverage and grant scope; this module never authorizes a resume.
use sha2::{Digest, Sha256};

use super::native::{ContinuityState, InstructionDelivery, SessionPosition, TurnObservation};

const MIN_PRIOR: u64 = 4096;
const MIN_DROP: u64 = 4096;
const DROP_PERCENT: u128 = 40;

pub(crate) fn delivery(
    previous: Option<&SessionPosition>,
    next: &SessionPosition,
    state: &ContinuityState,
    native_channel: bool,
) -> InstructionDelivery {
    use InstructionDelivery::*;
    if native_channel {
        return Native;
    }
    let Some(prior) =
        previous.filter(|p| p.role == next.role && p.conversation_id == next.conversation_id)
    else {
        return FallbackInitial;
    };
    if prior.instructions_revision != next.instructions_revision
        || prior.authority_revision != next.authority_revision
        || state.refresh_pending
    {
        FallbackRefresh
    } else {
        Retained
    }
}

/// Call only after provider acceptance; never consume a refresh on preparation.
/// A basis identifies the native session, model/configuration and occupancy metric.
/// Missing or unverified samples are gaps, not zero or a reusable baseline.
pub(crate) fn next_state(
    previous: &ContinuityState,
    observation: &TurnObservation,
    delivered: InstructionDelivery,
) -> ContinuityState {
    use InstructionDelivery::*;
    let mut next = if delivered == FallbackInitial {
        ContinuityState::default()
    } else {
        previous.clone()
    };
    if delivered != Retained {
        next.refresh_pending = false;
        next.refresh_reason = None;
    }
    let sample = observation
        .usage
        .as_ref()
        .filter(|s| !s.basis.trim().is_empty());
    let dropped = next.usage.as_ref().zip(sample).is_some_and(|(a, b)| {
        let drop = a.occupied_tokens.saturating_sub(b.occupied_tokens);
        a.basis == b.basis
            && a.occupied_tokens >= MIN_PRIOR
            && drop >= MIN_DROP
            && u128::from(drop) * 100 >= u128::from(a.occupied_tokens) * DROP_PERCENT
    });
    let event = observation
        .compaction_id
        .as_deref()
        .filter(|s| !s.trim().is_empty());
    // An explicit event and a delayed post-compaction occupancy update are
    // one boundary. Start the silent-drop comparison chain over.
    next.usage = if event.is_some() {
        None
    } else {
        sample.cloned()
    };
    let new_event = event.is_some_and(|id| {
        // Retain compact fixed-width receipts across non-adjacent duplicates
        // (A, B, A). Provider text is not copied into role state. The role
        // resets this state when selecting a different native lineage.
        let key = format!("{:x}", Sha256::digest(id.as_bytes()));
        let seen = next.seen_compaction.get_or_insert_with(String::new);
        if seen
            .as_bytes()
            .as_chunks::<64>()
            .0
            .iter()
            .any(|entry| entry == key.as_bytes())
        {
            false
        } else {
            seen.push_str(&key);
            true
        }
    });
    // The native setting is reapplied on reopen. Never inject standing text
    // into a user turn on a native route, even immediately after compaction.
    let reason = if new_event {
        Some("compaction_event")
    } else if event.is_none()
        && dropped
        && next.refresh_reason.as_deref() != Some("compaction_event")
    {
        Some("context_drop")
    } else {
        None
    };
    next.model_refresh_pending = reason.is_some();
    if delivered != Native
        && let Some(reason) = reason
    {
        next.refresh_pending = true;
        next.refresh_reason = Some(reason.into());
    }
    next
}

/// All callers own a completed exchange. Never suppress a future update on the
/// basis of an offer alone: a rendered prompt is not a provider checkpoint.
pub(crate) fn accepted_state(
    prior: &ContinuityState,
    plan: &super::native::NativePlan,
    delivered: InstructionDelivery,
) -> ContinuityState {
    let mut state = next_state(
        prior,
        &plan.observation.get().cloned().unwrap_or_default(),
        delivered,
    );
    state.native_prefix = plan
        .completed
        .get()
        .and_then(|_| plan.native_prefix.get())
        .cloned();
    state.model_view = plan
        .completed
        .get()
        .and_then(|_| plan.offered_view.get())
        .map(|v| v.receipt.clone());
    state
}

#[cfg(test)]
mod model_delivery_tests {
    use super::super::native::{Checkpoint, NativePlan, TurnView, ViewReceipt};
    use super::*;
    use serde_json::json;

    fn view(day: &str, location: &str) -> TurnView {
        TurnView {
            receipt: ViewReceipt {
                day: day.into(),
                environment: Some(location.into()),
                tools: [("bash".into(), "schema-1".into())].into(),
            },
            environment: Some(location.into()),
            tools: [("bash".into(), "command or saved id".into())].into(),
        }
    }

    #[test]
    fn native_first_prefix_is_reapplied_while_only_changed_facts_enter_history() {
        let first = NativePlan {
            delivery: Some(InstructionDelivery::Native),
            ..Default::default()
        };
        first
            .offered_view
            .set(view("2026-12-22", "/workspace/one"))
            .unwrap();
        let initial = first.native_instructions("Standing", false);
        assert!(initial.contains("2026-12-22") && initial.contains("/workspace/one"));
        assert!(first.with_turn_update(false).is_none());
        let prior = first.offered_view.get().unwrap().receipt.clone();
        let after = NativePlan {
            delivery: first.delivery,
            prior_view: Some(prior.clone()),
            prior_native_prefix: first.native_prefix.get().cloned(),
            ..Default::default()
        };
        after
            .offered_view
            .set(view("2026-12-22", "/workspace/two"))
            .unwrap();
        assert_eq!(after.native_instructions("Standing", true), initial);
        assert_eq!(
            after.with_turn_update(true).as_deref(),
            Some("/workspace/two")
        );
        let replacement = NativePlan {
            delivery: after.delivery,
            prior_view: Some(prior),
            prior_native_prefix: first.native_prefix.get().cloned(),
            ..Default::default()
        };
        replacement
            .offered_view
            .set(view("2026-12-23", "/workspace/new"))
            .unwrap();
        assert!(
            replacement
                .native_instructions("Standing", false)
                .contains("/workspace/new")
        );
        assert!(replacement.with_turn_update(false).is_none());
    }

    #[test]
    fn missing_checkpoint_never_commits_receipt_and_new_metadata_defaults() {
        let prior: ContinuityState = serde_json::from_value(json!({
            "refresh_pending":false,"refresh_reason":null,"seen_compaction":null,"usage":null
        }))
        .unwrap();
        let p = NativePlan {
            delivery: Some(InstructionDelivery::Native),
            ..Default::default()
        };
        p.offered_view
            .set(view("2026-12-22", "/workspace/one"))
            .unwrap();
        p.native_instructions("Standing", false);
        let st = accepted_state(&prior, &p, InstructionDelivery::Native);
        assert!(st.model_view.is_none() && st.native_prefix.is_none());
        let cp: Checkpoint = serde_json::from_value(json!({
            "selection":{"profile_id":null,"configuration":{"agent_id":"pi","model":"fixture","options":{}}},
            "session_id":"s","profile":"p","binding_salt":"s","history":""
        })).unwrap();
        assert!(p.completed.set(cp).is_ok());
        let st = accepted_state(&prior, &p, InstructionDelivery::Native);
        assert_eq!(
            st.model_view,
            Some(p.offered_view.get().unwrap().receipt.clone())
        );
        assert_eq!(st.native_prefix.as_ref(), p.native_prefix.get());
    }
}
