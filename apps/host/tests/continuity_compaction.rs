//! Exercise the production policy and serialized state without a runtime or credentials.
#![allow(
    dead_code,
    reason = "This test mounts the production continuity types in isolation"
)]
#[path = "../src/plan/continuity.rs"]
mod continuity;
#[path = "../src/plan/native.rs"]
mod native;

use continuity::{delivery, next_state};
use native::{
    ContinuityState, InstructionDelivery::*, SessionPosition, TurnObservation, UsageSample,
};

fn observe(basis: &str, tokens: u64, event: Option<&str>) -> TurnObservation {
    TurnObservation {
        usage: Some(UsageSample {
            basis: basis.into(),
            occupied_tokens: tokens,
        }),
        compaction_id: event.map(str::to_owned),
    }
}
fn pos() -> SessionPosition {
    SessionPosition {
        role: "captain".into(),
        conversation_id: "captain".into(),
        authority_revision: "scope-3".into(),
        instructions_revision: "i1".into(),
        context_revision: "c1".into(),
        covered_exchange: "x1".into(),
    }
}

#[test]
fn explicit_event_arms_exactly_one_confirmed_fallback_refresh_and_survives_restart() {
    let p = pos();
    let clean = ContinuityState::default();
    assert_eq!(delivery(None, &p, &clean, false), FallbackInitial);
    let armed = next_state(
        &clean,
        &observe("native:s1/window", 10_240, Some("s1/e1")),
        FallbackInitial,
    );
    let persisted: ContinuityState =
        serde_json::from_str(&serde_json::to_string(&armed).unwrap()).unwrap();
    // Merely rendering or failing preparation cannot consume the persisted decision.
    assert_eq!(delivery(Some(&p), &p, &persisted, false), FallbackRefresh);
    assert_eq!(
        persisted.refresh_reason.as_deref(),
        Some("compaction_event")
    );
    // A repeated ID and the corresponding drop must not arm a second envelope.
    let used = next_state(
        &persisted,
        &observe("native:s1/window", 6_144, Some("s1/e1")),
        FallbackRefresh,
    );
    assert_eq!(delivery(Some(&p), &p, &used, false), Retained);
    let newer = next_state(
        &used,
        &observe("native:s1/window", 100, Some("s1/e2")),
        Retained,
    );
    assert_eq!(newer.refresh_reason.as_deref(), Some("compaction_event"));
    let old_again = next_state(
        &newer,
        &observe("native:s1/window", 98, Some("s1/e1")),
        FallbackRefresh,
    );
    assert!(!old_again.refresh_pending);
    let native = next_state(
        &newer,
        &observe("native:s1/window", 99, Some("s1/e3")),
        Native,
    );
    assert_eq!(delivery(Some(&p), &p, &newer, true), Native);
    assert!(!native.refresh_pending);
}

#[test]
fn drop_requires_absolute_relative_and_contiguous_same_basis() {
    let baseline = next_state(
        &ContinuityState::default(),
        &observe("s1/window-A", 10_240, None),
        Retained,
    );
    let step = |basis, n| next_state(&baseline, &observe(basis, n, None), Retained);
    let armed = step("s1/window-A", 6144);
    assert_eq!(armed.refresh_reason.as_deref(), Some("context_drop"));
    assert_eq!(
        delivery(Some(&pos()), &pos(), &armed, false),
        FallbackRefresh
    );
    assert!(!step("s1/window-A", 6145).refresh_pending);
    assert!(!step("s2/window-A", 0).refresh_pending);
    assert!(!step("s1/window-B", 0).refresh_pending);
    let gap = next_state(&baseline, &TurnObservation::default(), Retained);
    assert!(!next_state(&gap, &observe("s1/window-A", 0, None), Retained).refresh_pending);
    for (from, to, expected) in [
        (4095, 0, false),
        (4096, 0, true),
        (20000, 15904, false),
        (u64::MAX, 0, true),
    ] {
        let prior = next_state(
            &ContinuityState::default(),
            &observe("a", from, None),
            Retained,
        );
        assert_eq!(
            next_state(&prior, &observe("a", to, None), Retained).refresh_pending,
            expected
        );
    }
}

#[test]
fn instructions_and_context_revisions_are_not_interchangeable() {
    let prior = pos();
    let mut next = prior.clone();
    next.context_revision = "new context".into();
    next.covered_exchange = "new boundary".into();
    let state = ContinuityState::default();
    assert_eq!(delivery(Some(&prior), &next, &state, false), Retained);
    next.instructions_revision = "new instructions".into();
    assert_eq!(
        delivery(Some(&prior), &next, &state, false),
        FallbackRefresh
    );
    next.conversation_id = "other".into();
    assert_eq!(
        delivery(Some(&prior), &next, &state, false),
        FallbackInitial
    );
    assert_eq!(delivery(Some(&prior), &next, &state, true), Native);
}

// The delivery state records what was positively shown, not the caller's
// authority. Exercise the production view delta independently of any provider.
#[test]
fn retained_catalog_separates_date_worktrees_and_tool_copy() {
    use native::{TurnView, ViewReceipt};
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;
    let view = |day: &str, env: &str, phase: &str| {
        let mut tools: BTreeMap<String, String> = (0..12)
            .map(|i| {
                (
                    format!("kept{i}"),
                    format!("kept{i}(args: {{}}): Promise<string>"),
                )
            })
            .collect();
        tools.insert(
            "read".into(),
            format!("read(args: {{ mode: '{phase}' }}): Promise<string>"),
        );
        let unique = if phase == "specify" {
            "specify.propose"
        } else {
            "worker.message"
        };
        tools.insert(
            unique.into(),
            format!("{unique}(args: {{}}): Promise<string>"),
        );
        let digest = |s: &str| format!("{:x}", Sha256::digest(s.as_bytes()));
        TurnView {
            receipt: ViewReceipt {
                day: day.into(),
                environment: Some(digest(env)),
                tools: tools.iter().map(|(k, v)| (k.clone(), digest(v))).collect(),
            },
            environment: Some(env.into()),
            tools,
        }
    };
    let prior = view("2026-10-04", "/workspace/alpha", "specify");
    let full = prior.update(None).unwrap();
    assert!(full.contains("specify.propose") && full.contains("/workspace/alpha"));
    assert!(prior.update(Some(&prior.receipt)).is_none());
    let tomorrow = view("2026-10-05", "/workspace/alpha", "specify");
    let delta = tomorrow.update(Some(&prior.receipt)).unwrap();
    assert!(
        delta.contains("2026-10-05")
            && !delta.contains("specify.propose")
            && !delta.contains("/workspace/alpha")
    );
    let moved = view("2026-10-05", "/workspace/bravo", "specify");
    let delta = moved.update(Some(&tomorrow.receipt)).unwrap();
    assert!(delta.contains("/workspace/bravo") && !delta.contains("kept0"));
    let changed = view("2026-10-05", "/workspace/bravo", "build");
    let delta = changed.update(Some(&moved.receipt)).unwrap();
    assert!(
        delta.contains("specify.propose")
            && delta.contains("worker.message")
            && delta.contains("read("),
        "{delta}"
    );
    assert!(
        !delta.contains("kept0"),
        "stable declarations repeated: {delta}"
    );
    assert!(changed.update(Some(&changed.receipt)).is_none());
    assert!(
        changed.update(None).unwrap().contains("kept0"),
        "new session must get full view"
    );
}
