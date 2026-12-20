use super::*;
use sakti_protocol::{ApprovalStatus, ToolActivity, ToolStatus};
use serde_json::json;
use std::sync::Barrier;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};

use CodemodeWsEvent as Event;
use ConversationScope::{Plan, Specify};

pub(crate) fn delta(s: &str) -> Event {
    Event::TextDelta { delta: s.into() }
}

pub(crate) fn examples() -> Vec<Event> {
    let mut tool: ToolActivity = serde_json::from_value(json!({
        "ordinal": 1, "kind": "read", "name": "read", "status": "running"
    }))
    .unwrap();
    let started = Event::ToolStarted { tool: tool.clone() };
    tool.path = Some("README.md".into());
    let updated = Event::ToolUpdated { tool: tool.clone() };
    tool.status = ToolStatus::Completed;
    vec![
        delta("Hel"),
        delta("lo"),
        Event::ThinkingDelta {
            delta: "hmm".into(),
        },
        started,
        updated,
        Event::ToolFinished { tool },
        Event::ScriptUpdated {
            script: serde_json::from_value(json!({
                "script_id": "s", "line_count": 1, "status": "running", "code": "return 1"
            }))
            .unwrap(),
        },
        Event::SubagentUpdated {
            ordinal: None,
            run: serde_json::from_value(json!({
                "id": "r", "preset": "read", "title": "Review", "task": "Review", "reply": "",
                "status": "running", "started_ms": 12
            }))
            .unwrap(),
        },
        Event::ApprovalPending {
            ordinal: None,
            approval: serde_json::from_value(json!({
                "approval_id": "a", "scope": "plan", "conversation_id": "conv-1", "turn_id": "t",
                "script_id": "s", "tool_name": "read", "title": "Read?", "summary": "Review",
                "can_switch_mode": false, "status": "pending", "created_ms": 14
            }))
            .unwrap(),
        },
        Event::ApprovalResolved {
            approval_id: "a".into(),
            status: ApprovalStatus::Approved,
        },
        Event::TurnFinished {
            status: "completed".into(),
            error: None,
        },
    ]
}

#[test]
fn all_event_kinds_are_immediately_observable() {
    let hub = WsHub::new();
    let mut sub = hub.subscribe(Plan, "conv-1".into(), None);
    for (i, event) in examples().into_iter().enumerate() {
        let seq = hub.publish(Plan, "conv-1", "t", event.clone());
        assert_eq!(seq, i as u64 + 1);
        let env = sub.live.rx.try_recv().unwrap();
        assert_eq!(
            (env.seq, env.event, env.turn_id.as_str()),
            (seq, event, "t")
        );
        assert_eq!(sub.live.rx.try_recv(), Err(TryRecvError::Empty));
    }
}

#[test]
fn concurrent_publishers_and_subscriber_have_one_contiguous_cut() {
    let hub = WsHub::new();
    let start = Barrier::new(4);
    let mut sub = std::thread::scope(|s| {
        for scope in [Plan, Plan, Specify] {
            let hub = &hub;
            let start = &start;
            s.spawn(move || {
                start.wait();
                for _ in 0..32 {
                    hub.publish(scope, "shared", "turn", delta("a"));
                }
            });
        }
        start.wait();
        hub.subscribe(Plan, "shared".into(), Some(0))
    });
    assert_eq!(hub.current_seq(Plan, "shared"), 64);
    assert_eq!(hub.current_seq(Specify, "shared"), 32);
    let ReplayOutcome::Events(mut all) = sub.replay else {
        panic!("unexpected gap")
    };
    while let Ok(env) = sub.live.rx.try_recv() {
        all.push(env);
    }
    assert!(all.iter().all(|e| e.scope == Plan && e.id == "shared"));
    assert!(all.iter().map(|e| e.seq).eq(1..=64));
}

#[test]
fn replay_floor_inclusive_head_future_and_restart() {
    let hub = WsHub::new();
    let head = REPLAY_CAPACITY as u64 + 2;
    for _ in 0..head {
        hub.publish(Plan, "c", "t", delta("x"));
    }
    let replay = |after| hub.subscribe(Plan, "c".into(), after).replay;
    let ReplayOutcome::Events(events) = replay(Some(2)) else {
        panic!("expected replay")
    };
    assert!(events.iter().map(|e| e.seq).eq(3..=head));
    for after in [Some(head), None] {
        assert!(matches!(replay(after), ReplayOutcome::Events(v) if v.is_empty()));
    }
    for after in [1, head + 1] {
        assert!(matches!(
            replay(Some(after)),
            ReplayOutcome::ResyncRequired { .. }
        ));
    }
    assert!(matches!(
        WsHub::new().subscribe(Plan, "c".into(), Some(head)).replay,
        ReplayOutcome::ResyncRequired { .. }
    ));
}

#[tokio::test]
async fn slow_receiver_reports_lag_then_retained_events() {
    let hub = WsHub::new();
    let mut sub = hub.subscribe(Plan, "c".into(), None);
    for _ in 0..=CHANNEL_CAPACITY {
        hub.publish(Plan, "c", "turn", delta("x"));
    }
    assert_eq!(sub.live.rx.recv().await, Err(RecvError::Lagged(1)));
    assert_eq!(sub.live.rx.try_recv().unwrap().seq, 2);
}

#[test]
fn eviction_preserves_watermarks_and_unknown_ids_leave_no_trace() {
    let hub = WsHub::new();
    drop(hub.subscribe(Plan, "unknown".into(), None));
    assert!(hub.0.lock().unwrap().streams.is_empty());
    let active = hub.subscribe(Plan, "active".into(), None);
    hub.publish(Plan, "active", "t", delta("held"));
    for n in 0..=IDLE_RING_LIMIT {
        hub.publish(Plan, n.to_string(), "t", delta("x"));
    }
    assert_eq!(hub.0.lock().unwrap().streams.len(), IDLE_RING_LIMIT + 1);
    assert_eq!(hub.current_seq(Plan, "0"), 1);
    assert!(matches!(
        hub.subscribe(Plan, "0".into(), Some(0)).replay,
        ReplayOutcome::ResyncRequired { .. }
    ));
    assert_eq!(hub.publish(Plan, "0", "t", delta("new")), 2);
    assert_eq!(hub.subscriber_count(Plan, "active"), 1);
    drop(active);
    assert_eq!(hub.subscriber_count(Plan, "active"), 0);
}
