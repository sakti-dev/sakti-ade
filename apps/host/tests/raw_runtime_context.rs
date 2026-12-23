//! Exercise production role dispatch, the private bridge, helper, SQLite and Raw endpoint;
//! only the three remote providers are replaced with credential-free protocol peers.
#![allow(
    dead_code,
    unused_imports,
    reason = "Mount the production services and test helpers"
)]
include!("../src/main.rs");
mod agent_toolkits_fixtures;
#[path = "raw_runtime_context_fixtures/codex.rs"]
mod codex_raw;
#[path = "raw_runtime_context_fixtures/pi.rs"]
mod pi_raw;
mod support;
#[path = "raw_runtime_context_fixtures/vibe.rs"]
mod vibe_raw;

async fn latest_context_operation(db: &mut reylo::sqlx::SqliteConnection) -> String {
    reylo::sqlx::query_scalar(
        "SELECT operation_id FROM conversation_context_inputs ORDER BY ordinal DESC LIMIT 1",
    )
    .fetch_one(db)
    .await
    .unwrap()
}

async fn read_page(host: &agent_toolkits_fixtures::Host, op: &str) -> serde_json::Value {
    host.poll(&format!("/v1/conversation-context/{op}/raw"), |p| {
        p["events"]
            .as_array()
            .is_some_and(|events| events.iter().any(|e| e["kind"] == "turn_end"))
    })
    .await
}
fn assert_wire(p: &serde_json::Value, runtime: &str) {
    assert_eq!(p["capture_status"], "recorded");
    assert_eq!(p["runtime"], runtime);
    let events = p["events"].as_array().unwrap();
    assert!(
        events
            .windows(2)
            .all(|w| w[0]["seq"].as_u64() < w[1]["seq"].as_u64())
    );
    let data = p.to_string();
    for forbidden in [
        "private-account-sentinel",
        "native-only-sentinel",
        "old replay (never stream)",
        "account/read",
        "auth.json",
        "developerInstructions",
        "fixture-only",
    ] {
        assert!(!data.contains(forbidden));
    }
    let mut it = events.iter();
    let mut find = |channel: &str, kind: &str| {
        it.find(|e| e["channel"] == channel && e["kind"] == kind)
            .unwrap()
    };
    let prompt = find("adapter", "prompt");
    assert_eq!(prompt["direction"], "host_to_runtime");
    let outer = find("adapter", "tool_call");
    assert!(outer["payload"]["code"].is_string());
    let inner = find("codemode", "tool_call");
    let settled = find("codemode", "tool_result");
    assert!(inner["call_id"].is_string() && inner["script_id"].is_string());
    assert_eq!(inner["call_id"], settled["call_id"]);
    assert_eq!(inner["script_id"], settled["script_id"]);
    let wire = find("adapter", "tool_result");
    assert_eq!(outer["call_id"], wire["call_id"]);
    assert_eq!(wire["script_id"], settled["script_id"]);
    assert!(!wire["payload"]["isError"].as_bool().unwrap());
    assert!(find("adapter", "assistant_delta")["payload"].is_object());
    assert!(find("adapter", "turn_end")["payload"].is_object());
}
