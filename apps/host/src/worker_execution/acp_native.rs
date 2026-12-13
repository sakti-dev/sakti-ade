//! Shared ACP v1 framing, not a shared permission policy.
use super::token;
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

pub(crate) fn field(v: &Value) -> Result<&str, E> {
    v.as_str().filter(|s| token(s)).ok_or(E::Protocol)
}

pub(crate) fn result(frame: &Value, request: u64) -> Result<&Value, E> {
    if frame["jsonrpc"] != "2.0"
        || frame["id"].as_u64() != Some(request)
        || frame.get("method").is_some()
    {
        return Err(E::Protocol);
    }
    match (frame.get("result"), frame.get("error")) {
        (Some(v), None) if v.is_object() => Ok(v),
        (None, Some(e)) if e["code"].as_i64() == Some(-32000) => Err(E::AuthRequired),
        _ => Err(E::Protocol),
    }
}

pub(crate) fn setting<'a>(
    options: &'a Value,
    key: &str,
    target: Option<&str>,
) -> Result<&'a str, E> {
    let invalid = if key == "mode" {
        E::PolicyUnsupported
    } else {
        E::UnsupportedConfiguration
    };
    let list = options
        .as_array()
        .filter(|v| v.len() <= 128)
        .ok_or(invalid)?;
    let mut matches = list
        .iter()
        .filter(|v| v["id"] == key || v["category"] == key);
    let row = matches.next().ok_or(invalid)?;
    if matches.next().is_some()
        || row["type"] != "select"
        || row["id"] != key
        || (key == "mode" && row["category"] != "mode")
    {
        return Err(invalid);
    }
    let current = field(&row["currentValue"]).map_err(|_| invalid)?;
    let mut values = BTreeSet::new();
    for group in row["options"]
        .as_array()
        .filter(|v| v.len() <= 128)
        .ok_or(invalid)?
    {
        let items = match group.get("options") {
            Some(inner) => inner.as_array().ok_or(invalid)?.as_slice(),
            None => std::slice::from_ref(group),
        };
        for item in items {
            if values.len() >= 128 || !values.insert(field(&item["value"]).map_err(|_| invalid)?) {
                return Err(invalid);
            }
        }
    }
    if !values.contains(current) || target.is_some_and(|value| !values.contains(value)) {
        return Err(invalid);
    }
    Ok(current)
}

// A complete, unpaginated inventory. Empty / absent / malformed evidence
// are not interchangeable. In particular an RPC error never means "gone".
pub(crate) fn listed(reply: &Value, cwd: &Path, expected: Option<&str>) -> bool {
    if !reply["nextCursor"].is_null() {
        return false;
    }
    match (reply["sessions"].as_array().map(Vec::as_slice), expected) {
        (Some([]), None) => true,
        (Some([row]), Some(id)) => row["sessionId"] == id && row["cwd"] == json!(cwd) && idle(row),
        _ => false,
    }
}

// ACP v1 does not require status or an ID echo in a load/resume response.
// Reject contradictory evidence; don't invent an idle extension. The
// exchange also binds the RPC ID, store, inventory and pre-prompt events.
fn idle(value: &Value) -> bool {
    value.get("status").is_none_or(|s| s == "idle")
        && value.get("busy").is_none_or(|b| b == false)
        && value.get("isStreaming").is_none_or(|b| b == false)
        && value.get("pendingMessageCount").is_none_or(|n| n == 0)
        && value.get("turnId").is_none()
}

pub(crate) fn bound<'a>(
    reply: &'a Value,
    cwd: &Path,
    expected: Option<&'a str>,
) -> Result<&'a str, E> {
    if !idle(reply) || reply.get("cwd").is_some_and(|v| v != &json!(cwd)) {
        return Err(E::PolicyUnsupported);
    }
    match (reply.get("sessionId"), expected) {
        (None, Some(id)) => Ok(id),
        (Some(v), Some(id)) if v == id => Ok(id),
        (Some(v), None) => field(v),
        _ => Err(E::Protocol),
    }
}
