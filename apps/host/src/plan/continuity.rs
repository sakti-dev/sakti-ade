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
    if delivered != Native
        && let Some(reason) = reason
    {
        next.refresh_pending = true;
        next.refresh_reason = Some(reason.into());
    }
    next
}
