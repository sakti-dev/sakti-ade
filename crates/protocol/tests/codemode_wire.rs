use sakti_protocol::*;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

fn wire<T: DeserializeOwned + Serialize>(v: Value) {
    let decoded: T = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), v);
}

#[test]
fn legacy_activity_bytes_do_not_change() {
    let tool = r#"{"ordinal":1,"kind":"other","path":null,"status":"running"}"#;
    let turn = format!(r#"{{"started_ms":9,"ended_ms":null,"calls":[{tool}],"truncated":false}}"#);
    let tool_value: ToolActivity = serde_json::from_str(tool).unwrap();
    let turn_value: TurnActivity = serde_json::from_str(&turn).unwrap();
    assert_eq!(serde_json::to_string(&tool_value).unwrap(), tool);
    assert_eq!(serde_json::to_string(&turn_value).unwrap(), turn);
}

#[test]
fn new_http_contracts_and_scope_keys_round_trip() {
    assert_eq!(WS_PATH, "/v1/ws");
    assert_eq!(CODEMODE_APPROVALS_PATH, "/v1/codemode/approvals");
    assert_eq!(CODEMODE_ARTIFACTS_PATH, "/v1/codemode/artifacts");
    for key in [
        "plan",
        "onboarding",
        "specify",
        "worker",
        "verify",
        "subagent",
    ] {
        assert_eq!(ConversationScope::parse(key).unwrap().as_str(), key);
        wire::<ConversationScope>(json!(key));
    }
    assert!(ConversationScope::parse("captain").is_none());
    wire::<ToolStatus>(json!("pending_approval"));
    wire::<ApprovalDecisionRequest>(json!({"decision":"approve_once"}));
    wire::<ApprovalDecisionRequest>(json!({"decision":"approve_for_session"}));
    wire::<ApprovalDecisionResponse>(json!({"approval_id":"a","status":"approved_for_session"}));
    wire::<ApprovalDecisionRequest>(json!({"decision":"deny","note":"not now"}));
    wire::<ApprovalDecisionRequest>(json!({"decision":"switch_mode","mode":"accept_edits"}));
    wire::<ApprovalDecisionResponse>(json!({"approval_id":"a","status":"mode_switched"}));
    wire::<CodemodeOverflowSlice>(json!({
        "artifact_id":"a","content":"Δ","offset_bytes":4,"returned_bytes":2,
        "total_bytes":6,"truncated":false,
    }));
}

#[test]
fn scripts_approvals_and_each_live_event_round_trip() {
    let tool = json!({
        "ordinal":1,"kind":"read","name":"read","path":"src/x","status":"pending_approval",
        "parent_script_id":"s","project":"p","target_summary":"target","detail_preview":"line",
        "duration_ms":20,"parallel_group":"g",
    });
    let script = json!({
        "script_id":"s","line_count":4,"status":"timed_out","duration_ms":100,
        "code":"await tools.read(arg)","console_output":"start","return_preview":"{}",
        "error_message":"timed out","error_line":2,"paused_line":2,"overflow_artifact_id":"blob",
    });
    let approval = json!({
        "approval_id":"a","scope":"onboarding","conversation_id":"c","turn_id":"t",
        "script_id":"s","tool_name":"bash","title":"Run command?","summary":"Inspect",
        "project":"p","command":"ls","cwd":".","path":"x","diff_preview":"+line",
        "paused_line":2,"current_mode":"ask_for_approval","can_switch_mode":true,
        "status":"pending","created_ms":12,
    });
    let subagent = json!({
        "id":"sub","preset":"explore","title":"title","task":"task","reply":"",
        "status":"running","started_ms":5,"ended_ms":null,
    });
    wire::<CodemodeScriptSummary>(script.clone());
    wire::<PendingApprovalCard>(approval.clone());
    wire::<TurnActivity>(json!({
        "started_ms":10,"ended_ms":null,"calls":[tool],"truncated":false,
        "scripts":[script],"pending_approval":approval,
    }));
    for message in [
        json!({"type":"subscribe","scope":"plan","id":"c"}),
        json!({"type":"subscribe","scope":"plan","id":"c","after_seq":123}),
        json!({"type":"unsubscribe","scope":"plan","id":"c"}),
        json!({"type":"ping","ts_ms":12}),
    ] {
        wire::<CodemodeWsClientMessage>(message);
    }
    for event in [
        json!({"type":"text_delta","delta":"ab"}),
        json!({"type":"thinking_delta","delta":"x"}),
        json!({"type":"tool_started","tool":tool}),
        json!({"type":"tool_updated","tool":tool}),
        json!({"type":"tool_finished","tool":tool}),
        json!({"type":"script_updated","script":script}),
        json!({"type":"subagent_updated","run":subagent}),
        json!({"type":"approval_pending","approval":approval}),
        json!({"type":"approval_resolved","approval_id":"a","status":"approved"}),
        json!({"type":"turn_finished","status":"completed"}),
        json!({"type":"turn_finished","status":"failed","error":"failed"}),
        json!({"type":"resync_required","reason":"sequence gap"}),
        json!({"type":"pong","ts_ms":14}),
    ] {
        wire::<CodemodeWsEnvelope>(json!({
            "seq":101,"scope":"onboarding","id":"c","turn_id":"t","ts_ms":14,"event":event,
        }));
    }
}
