use std::time::Duration;

pub(crate) const DEFAULT_MAX_OUTPUT_TOKENS: usize = 10_000;
pub(crate) const MAX_OUTPUT_TOKENS_CAP: usize = 20_000;
pub(crate) const CHARS_PER_TOKEN: usize = 4;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Status {
    Completed,
    Failed,
    TimedOut,
    Stalled,
    Aborted,
}

pub(crate) struct ScriptOutput<'a> {
    pub status: Status,
    pub elapsed: Duration,
    /// Ordered text() and explicit returned values, already serialized by the helper.
    pub items: &'a [String],
    pub console: &'a [String],
    pub error: Option<(&'a str, Option<u64>)>,
}

pub(crate) struct Formatted {
    pub text: String,
    pub truncated: bool,
    pub overflow_full_text: Option<String>,
}

pub(crate) fn format(
    output: ScriptOutput<'_>,
    max_output_tokens: Option<usize>,
    artifact_id: Option<&str>,
) -> Formatted {
    let status = match output.status {
        Status::Completed => "completed",
        Status::Failed => "failed",
        Status::TimedOut => "timed out",
        Status::Stalled => "stalled",
        Status::Aborted => "aborted",
    };
    let mut parts = vec![format!(
        "Script {status} ({:.1}s)",
        output.elapsed.as_secs_f64()
    )];
    parts.extend(output.items.iter().cloned());
    if !output.console.is_empty() {
        parts.push(format!(
            "<console_output>\n{}\n</console_output>",
            output.console.join("\n")
        ));
    }
    if let Some((msg, line)) = output.error {
        parts.push(match line {
            Some(n) => format!("Script error (line {n}): {msg}"),
            None => format!("Script error: {msg}"),
        });
    }
    let full = parts.join("\n\n");
    let chars = full.chars().count();
    let budget = max_output_tokens
        .unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS)
        .clamp(1, MAX_OUTPUT_TOKENS_CAP)
        * CHARS_PER_TOKEN;
    if chars <= budget {
        return Formatted {
            text: full,
            truncated: false,
            overflow_full_text: None,
        };
    }
    let artifact = artifact_id
        .map(|id| format!("; artifact_id={id}"))
        .unwrap_or_default();
    let notice = format!(
        "\n\n[… truncated; full output: {chars} chars, {} bytes{artifact} …]\n\n",
        full.len()
    );
    let notice = if notice.chars().count() > budget {
        if budget >= 13 {
            "[… truncated]".to_owned()
        } else {
            "…".to_owned()
        }
    } else {
        notice
    };
    let room = budget - notice.chars().count();
    let head = room.div_ceil(2);
    let tail = room - head;
    let first: String = full.chars().take(head).collect();
    let last = full
        .char_indices()
        .rev()
        .nth(tail.saturating_sub(1))
        .map_or(full.len(), |(p, _)| p);
    let last = if tail == 0 { "" } else { &full[last..] };
    Formatted {
        text: format!("{first}{notice}{last}"),
        truncated: true,
        overflow_full_text: Some(full),
    }
}
