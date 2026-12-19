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
        "commit" => object("oid:s short_oid:s author:s date:s subject:s"),
        "branch" => object("name:s oid:s is_current:b"),
        "read" => {
            json!({"oneOf":[object("path:s binary:b bytes:n mime_hint:s"),object("path:s content:s start_line:n end_line:n total_lines:n truncated:b")]})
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
        examples: vec![format!("text(await tools.{name}({example}));")],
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
            "Read a page of text or identify binary data.",
            "Offsets are 1-based; a page is at most 64 KiB.",
            "{path:'README.md'}",
            "path:s offset?:n limit?:n",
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
            "edit",
            "Apply disjoint exact replacements atomically.",
            "Each old_text must occur exactly once in the original.",
            "{path:'README.md',edits:[{old_text:'Draft',new_text:'Ready'}]}",
            "path:s edits:change[]",
            "path:s diff:s first_changed_line:n edits_applied:n",
        ),
        (
            "write",
            "Create or replace a worktree file.",
            "Use edit to preserve unrelated content.",
            "{path:'notes.txt',content:'done'}",
            "path:s content:s",
            "path:s bytes_written:n created:b",
        ),
        (
            "move",
            "Move an entry within one worktree.",
            "Destination replacement requires overwrite:true.",
            "{from:'a.txt',to:'b.txt'}",
            "from:s to:s overwrite?:b",
            "from:s to:s",
        ),
        (
            "rm",
            "Remove a worktree entry.",
            "Non-empty directory removal requires recursive:true.",
            "{path:'old.txt'}",
            "path:s recursive?:b",
            "path:s removed:b",
        ),
        (
            "bash",
            "Execute a shell command in the selected sandboxed worktree.",
            "No network or host home. Nonzero exit is returned as data.",
            "{command:'pwd'}",
            "command:s cwd?:s timeout_ms?:n",
            "output:s exit_code:n truncated:b wall_time_ms:n overflow_id?:nullable",
        ),
        (
            "git_status",
            "Summarize staged, unstaged and untracked paths.",
            "A pinned review has no mutable index.",
            "{}",
            "",
            "branch:nullable head:nullable dirty:b staged:s[] unstaged:s[] untracked:s[]",
        ),
        (
            "git_diff",
            "Inspect a bounded patch and diffstat.",
            "Verify compares only its frozen tree.",
            "{stat_only:true}",
            "base?:s head?:s paths?:s[] stat_only?:b",
            "diff:s stat:s truncated:b",
        ),
        (
            "git_log",
            "List commit headers.",
            "At most 100 entries; a pinned review sees its one commit.",
            "{limit:5}",
            "rev?:s limit?:n path?:s",
            "commits:commit[]",
        ),
        (
            "git_show",
            "Inspect one commit, optionally restricted to a path.",
            "Use a revision name, not command flags.",
            "{rev:'HEAD',stat_only:true}",
            "rev:s path?:s stat_only?:b",
            "oid:s subject:s body:s diff:s truncated:b",
        ),
        (
            "git_branches",
            "List local branches.",
            "Pinned reviews never enumerate mutable branch refs.",
            "{}",
            "",
            "current:nullable branches:branch[]",
        ),
    ];
    let mut tools: Vec<_> = rows
        .into_iter()
        .map(|(n, s, g, e, i, o)| {
            doc(
                n,
                n.starts_with("git_").then_some("git"),
                s,
                g,
                e,
                object(&format!("{i} project?:s")),
                if o == "read" { ty(o) } else { object(o) },
            )
        })
        .collect();
    tools.extend(super::codedb_tools::documents());
    tools
}

pub(crate) fn manage_script_doc() -> ToolDoc {
    doc(
        "manage_script",
        None,
        "Manage configured scripts in the authorized project.",
        "Use an existing script ID for run, restart or stop.",
        "{action:'status'}",
        object("action:s script_id?:s"),
        json!({}),
    )
}
