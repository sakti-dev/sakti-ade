use std::collections::HashSet;

use sakti_scheduler::Action::{ResumeExisting, StartNew};
use sakti_scheduler::SliceState::*;
use sakti_scheduler::{
    Grant, GraphError, Mission, Schedule, Slice, SliceState, WaitReason, Waiting, schedule,
};

fn slice(id: &str, state: SliceState, deps: &[&str]) -> Slice {
    Slice {
        id: id.into(),
        state,
        dependencies: deps.iter().map(|s| (*s).to_owned()).collect(),
    }
}

fn mission(id: &str, slices: Vec<Slice>) -> Mission {
    Mission {
        id: id.into(),
        slices,
    }
}

fn pending(id: &str, names: &[&str]) -> Mission {
    let slices = names.iter().map(|name| slice(name, Pending, &[])).collect();
    mission(id, slices)
}

fn start(m: &str, s: &str) -> Grant {
    Grant {
        mission_id: m.into(),
        slice_id: s.into(),
        action: StartNew,
    }
}

fn wait(m: &str, s: &str, reason: WaitReason) -> Waiting {
    Waiting {
        mission_id: m.into(),
        slice_id: s.into(),
        reason,
    }
}

#[test]
fn one_mission_fills_free_slots_in_recorded_not_lexical_order() {
    let snapshot = [pending("A", &["z", "a", "next"])];
    assert_eq!(
        schedule(&snapshot, 2, None).unwrap(),
        Schedule {
            grants: vec![start("A", "z"), start("A", "a")],
            waiting: vec![wait("A", "next", WaitReason::Capacity)],
            last_granted_mission: Some("A".into()),
        }
    );
}

#[test]
fn newly_ready_mission_receives_the_next_released_slot_without_preemption() {
    let mut a = pending("A", &["one", "two", "three"]);
    let first = schedule(std::slice::from_ref(&a), 2, None).unwrap();
    let cursor = first.last_granted_mission.as_deref();
    a.slices[0].state = Starting;
    a.slices[1].state = Running;
    let mut both = [a, pending("B", &["consumer"])];
    let full = schedule(&both, 2, cursor).unwrap();
    assert!(full.grants.is_empty());
    assert_eq!(full.last_granted_mission.as_deref(), Some("A"));
    both[0].slices[0].state = Integrated;
    assert_eq!(
        schedule(&both, 2, cursor).unwrap(),
        Schedule {
            grants: vec![start("B", "consumer")],
            waiting: vec![wait("A", "three", WaitReason::Capacity)],
            last_granted_mission: Some("B".into()),
        }
    );
}

#[test]
fn stopped_workers_release_capacity_but_only_explicit_resumption_can_reuse_an_attempt() {
    let snapshot = [mission(
        "M",
        vec![
            slice("integrating", AwaitingIntegration, &[]),
            slice("approval", WaitingForApproval, &[]),
            slice("paused", Paused, &[]),
            slice("resume", ResumeReady, &[]),
            slice("failed", Failed, &["approval"]),
            slice("cancelled", Cancelled, &["approval"]),
            slice("interrupted", Interrupted, &["approval"]),
            slice("conflict", IntegrationConflict, &["approval"]),
            slice("fresh", Pending, &[]),
        ],
    )];
    let decision = schedule(&snapshot, 2, None).unwrap();
    assert_eq!(
        decision.grants,
        vec![
            Grant {
                mission_id: "M".into(),
                slice_id: "resume".into(),
                action: ResumeExisting,
            },
            start("M", "fresh"),
        ]
    );
    assert_eq!(
        decision.waiting,
        vec![
            wait("M", "integrating", WaitReason::IntegrationRequired),
            wait("M", "approval", WaitReason::ApprovalRequired),
            wait("M", "paused", WaitReason::Paused),
            wait("M", "failed", WaitReason::RetryRequired),
            wait("M", "cancelled", WaitReason::RetryRequired),
            wait("M", "interrupted", WaitReason::ResumeRequired),
            wait("M", "conflict", WaitReason::ConflictRecoveryRequired),
        ]
    );
}

#[test]
fn diamond_requires_both_integrations_and_never_unlocks_from_a_grant() {
    let mut graph = [mission(
        "product",
        vec![
            slice("contract", Integrated, &[]),
            slice("api", Pending, &["contract"]),
            slice("desktop", Pending, &["contract"]),
            slice("acceptance", Pending, &["desktop", "api"]),
        ],
    )];
    let parallel = schedule(&graph, 3, None).unwrap();
    assert_eq!(
        parallel.grants,
        vec![start("product", "api"), start("product", "desktop")]
    );
    assert_eq!(
        parallel.waiting,
        vec![wait(
            "product",
            "acceptance",
            WaitReason::Prerequisites(vec!["desktop".into(), "api".into()]),
        )]
    );
    graph[0].slices[1].state = Integrated;
    for not_integrated in [Running, AwaitingIntegration, IntegrationConflict] {
        graph[0].slices[2].state = not_integrated;
        let decision = schedule(&graph, 3, None).unwrap();
        assert!(decision.grants.is_empty());
        assert_eq!(
            decision.waiting.last(),
            Some(&wait(
                "product",
                "acceptance",
                WaitReason::Prerequisites(vec!["desktop".into()]),
            ))
        );
    }
    graph[0].slices[2].state = Integrated;
    assert_eq!(
        schedule(&graph, 3, None).unwrap().grants,
        vec![start("product", "acceptance")]
    );
}

#[test]
fn a_failed_prerequisite_blocks_only_its_dependents_including_resumptions() {
    let mut snapshot = [mission(
        "M",
        vec![
            slice("broken", Failed, &[]),
            slice("new", Pending, &["broken"]),
            slice("sleeping", ResumeReady, &["broken"]),
            slice("unrelated", Pending, &[]),
        ],
    )];
    let decision = schedule(&snapshot, 4, None).unwrap();
    assert_eq!(decision.grants, vec![start("M", "unrelated")]);
    let blocked = WaitReason::Prerequisites(vec!["broken".into()]);
    assert_eq!(
        decision.waiting,
        vec![
            wait("M", "broken", WaitReason::RetryRequired),
            wait("M", "new", blocked.clone()),
            wait("M", "sleeping", blocked),
        ]
    );
    snapshot[0].slices[0].state = Integrated;
    let decision = schedule(&snapshot, 1, None).unwrap();
    assert_eq!(decision.grants, vec![start("M", "new")]);
    assert_eq!(
        decision.waiting,
        vec![
            wait("M", "sleeping", WaitReason::Capacity),
            wait("M", "unrelated", WaitReason::Capacity),
        ]
    );
}

#[test]
fn references_cannot_borrow_a_slice_from_another_mission() {
    let snapshot = [
        pending("other", &["base"]),
        mission("M", vec![slice("consumer", Pending, &["base"])]),
    ];
    assert_eq!(
        schedule(&snapshot, 1, None),
        Err(GraphError::UnknownDependency {
            mission_id: "M".into(),
            slice_id: "consumer".into(),
            dependency_id: "base".into(),
        })
    );
}

#[test]
fn identity_is_unique_per_mission_but_slice_ids_may_be_reused() {
    let first = pending("A", &["unit"]);
    let other = pending("B", &["unit"]);
    assert_eq!(
        schedule(&[first.clone(), other], 2, None).unwrap().grants,
        vec![start("A", "unit"), start("B", "unit")]
    );
    assert_eq!(
        schedule(&[first.clone(), first], 0, None),
        Err(GraphError::DuplicateMission {
            mission_id: "A".into(),
        })
    );
    assert_eq!(
        schedule(&[pending("B", &["unit", "unit"])], 2, None),
        Err(GraphError::DuplicateSlice {
            mission_id: "B".into(),
            slice_id: "unit".into(),
        })
    );
}

#[test]
fn dependencies_cannot_repeat_even_for_a_finished_slice() {
    let snapshot = [mission(
        "A",
        vec![
            slice("consumer", Integrated, &["two", "one", "two"]),
            slice("one", Integrated, &[]),
            slice("two", Integrated, &[]),
        ],
    )];
    assert_eq!(
        schedule(&snapshot, 0, None),
        Err(GraphError::DuplicateDependency {
            mission_id: "A".into(),
            slice_id: "consumer".into(),
            dependency_id: "two".into(),
        })
    );
}

#[test]
fn self_dependency_is_a_single_member_cycle() {
    let snapshot = [mission("X", vec![slice("one", Pending, &["one"])])];
    assert_eq!(
        schedule(&snapshot, 1, None),
        Err(GraphError::Cycle {
            mission_id: "X".into(),
            slice_ids: vec!["one".into()],
        })
    );
}

#[test]
fn disconnected_cycle_names_only_cycle_members_even_without_capacity() {
    let snapshot = [
        pending("first", &["ready"]),
        mission(
            "second",
            vec![
                slice("independent", Pending, &[]),
                slice("downstream", Pending, &["z"]),
                slice("a", Integrated, &["z"]),
                slice("b", Running, &["a"]),
                slice("z", Failed, &["independent", "b"]),
            ],
        ),
    ];
    for limit in [0, 10] {
        assert_eq!(
            schedule(&snapshot, limit, None),
            Err(GraphError::Cycle {
                mission_id: "second".into(),
                slice_ids: vec!["z".into(), "b".into(), "a".into()],
            })
        );
    }
}

#[test]
fn a_long_forward_chain_is_valid_and_a_back_edge_excludes_the_entire_tail() {
    const DEPTH: usize = 40_000;
    let mut chain: Vec<_> = (0..DEPTH)
        .map(|i| slice(&i.to_string(), Integrated, &[&(i + 1).to_string()]))
        .collect();
    chain[0].state = Pending;
    chain.push(slice(&DEPTH.to_string(), Integrated, &[]));
    let mut snapshot = [mission("long", chain)];
    assert_eq!(
        schedule(&snapshot, 1, None).unwrap().grants,
        vec![start("long", "0")]
    );
    snapshot[0].slices[DEPTH].dependencies = vec![(DEPTH - 1).to_string()];
    assert_eq!(
        schedule(&snapshot, 0, None),
        Err(GraphError::Cycle {
            mission_id: "long".into(),
            slice_ids: vec![(DEPTH - 1).to_string(), DEPTH.to_string()],
        })
    );
}

#[test]
fn each_pass_rotates_through_missions_but_waits_stay_in_snapshot_order() {
    let snapshot = [
        pending("A", &["z", "a", "x"]),
        pending("B", &["b1", "b2"]),
        pending("C", &["c1", "c2", "c3"]),
    ];
    assert_eq!(
        schedule(&snapshot, 5, Some("B")).unwrap(),
        Schedule {
            grants: vec![
                start("C", "c1"),
                start("A", "z"),
                start("B", "b1"),
                start("C", "c2"),
                start("A", "a"),
            ],
            waiting: vec![
                wait("A", "x", WaitReason::Capacity),
                wait("B", "b2", WaitReason::Capacity),
                wait("C", "c3", WaitReason::Capacity),
            ],
            last_granted_mission: Some("A".into()),
        }
    );
    for cursor in [Some("C"), Some("gone"), None] {
        assert_eq!(
            schedule(&snapshot, 1, cursor).unwrap().grants,
            vec![start("A", "z")]
        );
    }
}

#[test]
fn a_blocked_cursor_keeps_its_place_but_does_not_reserve_a_slot() {
    let snapshot = [
        pending("A", &["x"]),
        mission("B", vec![slice("approval", WaitingForApproval, &[])]),
        pending("C", &["y", "z"]),
    ];
    assert_eq!(
        schedule(&snapshot, 3, Some("B")).unwrap(),
        Schedule {
            grants: vec![start("C", "y"), start("A", "x"), start("C", "z")],
            waiting: vec![wait("B", "approval", WaitReason::ApprovalRequired)],
            last_granted_mission: Some("C".into()),
        }
    );
}

#[test]
fn zero_or_lowered_capacity_never_preempts_or_moves_a_removed_cursor() {
    let snapshot = [
        pending("A", &["new"]),
        mission(
            "B",
            vec![
                slice("claimed", Starting, &[]),
                slice("busy", Running, &[]),
                slice("resume", ResumeReady, &[]),
            ],
        ),
    ];
    for limit in [0, 1, 2] {
        assert_eq!(
            schedule(&snapshot, limit, Some("gone")).unwrap(),
            Schedule {
                grants: vec![],
                waiting: vec![
                    wait("A", "new", WaitReason::Capacity),
                    wait("B", "resume", WaitReason::Capacity),
                ],
                last_granted_mission: Some("gone".into()),
            }
        );
    }
    assert_eq!(
        schedule(&[], 5, Some("gone")).unwrap(),
        Schedule {
            grants: vec![],
            waiting: vec![],
            last_granted_mission: Some("gone".into()),
        }
    );
}

#[test]
fn repeated_decisions_are_stable_and_use_each_free_slot_and_candidate_at_most_once() {
    let snapshot = [
        pending("A", &["a", "b", "c"]),
        pending("B", &["a", "b"]),
        mission(
            "C",
            vec![
                slice("a", Starting, &[]),
                slice("b", Running, &[]),
                slice("c", ResumeReady, &[]),
            ],
        ),
    ];
    let original = snapshot.clone();
    for limit in [0, 1, 2, 3, 4, 5, 6, 7, 8, usize::MAX] {
        for cursor in [None, Some("A"), Some("B"), Some("C"), Some("gone")] {
            let decision = schedule(&snapshot, limit, cursor).unwrap();
            assert_eq!(decision, schedule(&snapshot, limit, cursor).unwrap());
            assert_eq!(decision.grants.len(), limit.saturating_sub(2).min(6));
            let mut seen = HashSet::new();
            for grant in &decision.grants {
                assert!(seen.insert((&grant.mission_id, &grant.slice_id)));
            }
            for entry in &decision.waiting {
                assert_eq!(entry.reason, WaitReason::Capacity);
                assert!(seen.insert((&entry.mission_id, &entry.slice_id)));
            }
            assert_eq!(seen.len(), 6);
        }
    }
    assert_eq!(snapshot, original);
}
