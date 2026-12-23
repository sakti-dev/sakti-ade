//! The only structured output allowed out of the Leader boundary.
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Retry,
    AskUser,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Advice {
    action: Action,
    reason: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    suggested_direction: Option<String>,
}

#[derive(Serialize)]
pub(super) struct Recovery {
    pub attempt_id: String,
    pub state: &'static str,
    pub advice: Option<Advice>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assessment_attempts: Vec<serde_json::Value>,
}

pub(super) const MAX_RESPONSE: usize = 32 * 1024;

// Input is already the Worker adapter's sanitized assistant channel. Fail
// closed on residual paths, frames, permission material or credential markers.
// Never truncate before screening: a cutoff could remove a sensitive prefix.
pub(super) fn plain(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    !text.chars().any(|c| {
        (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            || matches!(c, '/' | '\\' | '{' | '}' | '<' | '>' | '$' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }) && ![
        "authorization", "permission", "approved action", "credential", "bearer",
        "token", "secret", "private key", "private_key", "password", "passwd", "cookie",
        "private_", "private-", ".env", ".ssh", ".npmrc", ".netrc", "access key",
        "api_key", "api-key", "apikey", "api key", "sk-", "ghp_", "github_pat_", "xox",
        "akia", "eyj", "-----begin", "jsonrpc", "tool_call", "tool_use", "session_id",
        "stdout", "stderr", "agent_message_chunk", "data:", "file:", "javascript:",
    ]
    .iter()
    .any(|key| lower.contains(*key))
        && !text.split(|c: char| !c.is_ascii_alphanumeric()).any(|part| {
            part.len() >= 24
                && part.bytes().any(|b| b.is_ascii_alphabetic())
                && part.bytes().any(|b| b.is_ascii_digit())
        })
}

pub(super) fn tail(output: &str) -> Option<String> {
    if output.trim().is_empty() || !plain(output) {
        return None;
    }
    let mut first = output.len().saturating_sub(8192);
    while !output.is_char_boundary(first) {
        first += 1;
    }
    Some(output[first..].to_owned())
}

fn advisory(s: &str, cap: usize) -> bool {
    if s.trim().is_empty()
        || s.len() > cap
        || !plain(s)
        || s.contains(['\u{60}', ';', '&', '|', '[', ']', '=', '@'])
    {
        return false;
    }
    // Suggestions are prose, never executable commands or tool arguments.
    let lower = s.to_ascii_lowercase();
    let mut words = lower.split_whitespace().peekable();
    while let Some(word) = words.next() {
        if words.peek().is_some()
            && matches!(
                word.trim_matches([':', '"', '\'']),
                "git"
                    | "sudo"
                    | "bash"
                    | "sh"
                    | "zsh"
                    | "curl"
                    | "wget"
                    | "rm"
                    | "chmod"
                    | "chown"
                    | "cargo"
                    | "npm"
                    | "npx"
                    | "node"
                    | "python"
                    | "python3"
                    | "powershell"
                    | "cmd"
                    | "exec"
                    | "eval"
                    | "command"
                    | "tool"
            )
        {
            return false;
        }
    }
    true
}

pub(super) fn parse(raw: &str) -> Option<Advice> {
    // Serde's derived struct visitor also accepts positional arrays.
    if raw.len() > MAX_RESPONSE || !raw.trim_start().starts_with('{') {
        return None;
    }
    let advice: Advice = serde_json::from_str(raw).ok()?;
    let value = serde_json::from_str(raw).ok()?;
    (serde_json::to_value(advice).ok()? == value).then_some(())?;
    validate(&value)
}

pub(super) fn validate(args: &serde_json::Value) -> Option<Advice> {
    let advice: Advice = serde_json::from_value(args.clone()).ok()?;
    // Serde also accepts externally tagged enum objects for unit variants.
    // Require a literal string action, never {"retry":null}.
    if serde_json::to_value(&advice).ok()? != *args {
        return None;
    }
    (advisory(&advice.reason, 1024)
        && advice
            .suggested_direction
            .as_deref()
            .is_none_or(|s| advisory(s, 4096)))
    .then_some(advice)
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn persisted_advice_rejects_duplicate_fields_and_non_string_actions() {
        assert!(parse(r#"{"action":"retry","action":"ask_user","reason":"Inspect the failed check.","suggested_direction":null}"#).is_none());
        assert!(parse(r#"{"action":{"retry":null},"reason":"Inspect the failed check.","suggested_direction":null}"#).is_none());
        assert!(parse(r#"{"action":"retry","reason":"Inspect the failed check.","suggested_direction":null}"#).is_some());
    }
}
