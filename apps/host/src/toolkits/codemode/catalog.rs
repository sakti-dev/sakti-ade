//! Closed built-in schemas; discovery and execution consult the same records.
use super::declarations::{NamespaceDoc, ToolDoc};
use serde_json::{Value, json};

pub(super) fn ns(name: &str, summary: &str, guide: &str) -> NamespaceDoc {
    NamespaceDoc {
        name: name.into(),
        summary: summary.into(),
        guide: Some(guide.into()),
        is_mcp: false,
    }
}

fn ty(s: &str) -> Value {
    if let Some(inner) = s.strip_suffix("[]") {
        return json!({"type":"array","items":ty(inner)});
    }
    match s {
        "s" => json!({"type":"string"}),
        "n" => json!({"type":"integer"}),
        "b" => json!({"type":"boolean"}),
        "nullable" => json!({"anyOf":[{"type":"string"},{"type":"null"}]}),
        "entry" => object("name:s kind:s size?:n"),
        "hit" => object("path:s line:n text:s before?:s[] after?:s[]"),
        "change" => object("old_text:s new_text:s"),
        "read_format" => json!({"type":"string","enum":["anchored","raw"]}),
        "web_format" => json!({"type":"string","enum":["markdown","text","raw"]}),
        "read" => {
            json!({"oneOf":[object("path:s binary:b bytes:n mime_hint:s"),object("path:s content:s start_line:n end_line:n total_lines:n truncated:b tag?:s anchored_content?:s")]})
        }
        _ => json!({}),
    }
}

pub(crate) fn object(fields: &str) -> Value {
    let mut props = json!({});
    let mut required = Vec::new();
    for field in fields.split_whitespace() {
        let (key, kind) = field.split_once(':').expect("catalog field");
        let name = key.trim_end_matches('?');
        if name == key {
            required.push(name);
        }
        props[name] = ty(kind);
    }
    json!({"type":"object","properties":props,"required":required,"additionalProperties":false})
}

pub(crate) fn doc(
    name: &str,
    namespace: Option<&str>,
    summary: &str,
    rule: &str,
    example: &str,
    input: Value,
    output: Value,
) -> ToolDoc {
    ToolDoc {
        name: name.into(),
        namespace: namespace.map(str::to_owned),
        summary: summary.into(),
        guidelines: vec![rule.into()],
        examples: vec![format!("text(await {name}({example}));")],
        input_schema: input,
        output_schema: output,
        mcp_annotations: None,
        is_mcp: false,
        inline_eligible: namespace.is_none(),
        omit_project_for_single_project: true,
    }
}

pub(super) fn builtins() -> Vec<ToolDoc> {
    let rows = [
        (
            "read",
            "Read a page of text or identify binary data. Returns snapshot tag and anchored lines for mutable worktree files by default.",
            "Offsets are 1-based; a page is at most 64 KiB. Pass format:'raw' to omit anchored_content.",
            "{path:'README.md'}",
            "path:s offset?:n limit?:n format?:read_format",
            "read",
        ),
        (
            "ls",
            "List directory entries lexicographically.",
            "Use find to search recursively.",
            "{}",
            "path?:s limit?:n",
            "entries:entry[] truncated:b",
        ),
        (
            "find",
            "Find relative paths matching a glob.",
            "Use a filename glob or a path glob relative to the search root.",
            "{pattern:'**/*.rs'}",
            "pattern:s path?:s limit?:n",
            "files:s[] truncated:b",
        ),
        (
            "grep",
            "Search text with regex or literal matching.",
            "Request context for nearby lines; binary data is skipped.",
            "{pattern:'TODO',literal:true}",
            "pattern:s path?:s glob?:s literal?:b ignore_case?:b context?:n limit?:n",
            "matches:hit[] total_shown:n truncated:b",
        ),
        (
            "hashline_edit",
            "Apply line-anchored edits using [path#TAG] from read.",
            "Try hashline_edit first when read returns anchors. If the snapshot is stale, reread the relevant lines and retry once. If anchors are unavailable or you are still struggling with the format, prefer apply_patch if you are an OpenAI model. Otherwise, prefer edit for exact text replacement. Single file per call: [path#TAG] header + PUT N.=M: / PUT <N: / PUT >N: / CUT N.=M + '+' payload rows.",
            "{input:'[README.md#1A2B]\\nPUT 1.=1:\\n+# Ready'}",
            "input:s",
            "path:s tag:s first_changed_line:n edits_applied:n diff:s updated_excerpt:s warnings:s[]",
        ),
        (
            "apply_patch",
            "Apply a multi-file Codex-format patch (*** Begin Patch ... *** End Patch).",
            "Try hashline_edit first when read returns anchors. If the snapshot is stale, reread the relevant lines and retry once. If anchors are unavailable or you are still struggling with the format, prefer apply_patch if you are an OpenAI model. Otherwise, prefer edit for exact text replacement. Supports Add File, Delete File, Update File, and Move to.",
            "{input:'*** Begin Patch\\n*** Update File: README.md\\n@@\\n-Draft\\n+Ready\\n*** End Patch'}",
            "input:s",
            "added:s[] modified:s[] deleted:s[] diff:s truncated:b",
        ),
        (
            "edit",
            "Apply disjoint exact replacements atomically.",
            "Try hashline_edit first when read returns anchors. If the snapshot is stale, reread the relevant lines and retry once. If anchors are unavailable or you are still struggling with the format, prefer apply_patch if you are an OpenAI model. Otherwise, prefer edit for exact text replacement. Each old_text must occur exactly once in the original.",
            "{path:'README.md',edits:[{old_text:'Draft',new_text:'Ready'}]}",
            "path:s edits:change[]",
            "path:s diff:s first_changed_line:n edits_applied:n",
        ),
        (
            "write",
            "Create or replace a worktree file.",
            "Use hashline_edit, apply_patch, or edit to preserve unrelated content.",
            "{path:'notes.txt',content:'done'}",
            "path:s content:s",
            "path:s bytes_written:n created:b",
        ),
        (
            "bash",
            "Execute a shell command in the selected sandboxed worktree (includes a read-only Git view for git status/diff/log/show).",
            "No network or host home; Git writes fail closed. Nonzero exit is returned as data.",
            "{command:'git status --short'}",
            "command:s cwd?:s timeout_ms?:n",
            "output:s exit_code:n truncated:b wall_time_ms:n overflow_id?:nullable",
        ),
    ];
    let mut tools: Vec<_> = rows
        .into_iter()
        .map(|(n, s, g, e, i, o)| {
            doc(
                n,
                None,
                s,
                g,
                e,
                object(&format!("{i} project?:s")),
                if o == "read" { ty(o) } else { object(o) },
            )
        })
        .collect();
    let mut web_fetch_doc = doc(
        "web_fetch",
        None,
        "Fetch a public HTTP(S) URL and extract readable Markdown, plain text, or raw text.",
        "Public http:// and https:// URLs only; loopback, private-network, link-local, metadata, and credentialed URLs are blocked. Defaults to format:'markdown' and 20s timeout.",
        "{url:'https://example.com'}",
        object("url:s format?:web_format max_chars?:n timeout_ms?:n"),
        object(
            "url:s final_url:s status:n content_type:s format:s content:s truncated:b title?:s overflow_id?:s",
        ),
    );
    web_fetch_doc.omit_project_for_single_project = false;
    tools.push(web_fetch_doc);
    tools.extend(super::codedb_tools::documents());
    tools
}

pub(crate) fn manage_script_doc() -> ToolDoc {
    doc(
        "script.manage",
        Some("script"),
        "Manage configured scripts in the authorized project.",
        "Use an existing script ID for run, restart or stop.",
        "{action:'status'}",
        object("action:s script_id?:s"),
        json!({}),
    )
}
