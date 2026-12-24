//! Closed built-in schemas; discovery and execution consult the same records.
use super::declarations::{NamespaceDoc, ToolDoc};
use crate::db::codemode::bash_output;
use sakti_runtime_contract::prompts::tools as tool_prompts;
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
        "exit" => json!({"anyOf":[{"type":"integer"},{"type":"null"}]}),
        "state" => json!({"type":"string","enum":["completed","interrupted","timed_out"]}),
        "pipe_state" => {
            json!({"type":"string","enum":["completed","interrupted","timed_out","failed"]})
        }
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

pub(crate) fn documented(
    name: &str,
    namespace: Option<&str>,
    copy: tool_prompts::ToolCopy,
    input: Value,
    output: Value,
) -> ToolDoc {
    doc(
        name,
        namespace,
        copy.summary,
        copy.usage,
        copy.example,
        input,
        output,
    )
}

pub(crate) fn provider_list_doc() -> ToolDoc {
    documented(
        "provider.list",
        Some("provider"),
        tool_prompts::PROVIDER_LIST,
        object("offset?:n"),
        json!({
            "type":"object",
            "required":["providers","next_offset"],
            "properties":{
                "providers":{"type":"array","items":{
                    "type":"object","required":["id","name","models"],
                    "properties":{
                        "id":ty("s"),
                        "name":ty("s"),
                        "models":{"type":"array","items":object("id:s name:s")}
                    }
                }},
                "next_offset":{"anyOf":[{"type":"integer"},{"type":"null"}]}
            }
        }),
    )
}

pub(crate) const WORKER_OBSERVATION_TOOLS: [&str; 3] =
    ["worker.list", "worker.status", "worker.read"];

pub(crate) fn worker_observation_doc(name: &str) -> Option<ToolDoc> {
    let (copy, args) = match name {
        "worker.list" => (tool_prompts::worker::OBSERVE_LIST, "cursor?:s"),
        "worker.status" => (tool_prompts::worker::OBSERVE_STATUS, "worker_id:s"),
        "worker.read" => (
            tool_prompts::worker::OBSERVE_READ,
            "worker_id:s attempt_id?:s cursor?:s",
        ),
        _ => return None,
    };
    Some(documented(
        name,
        Some("worker"),
        copy,
        object(args),
        json!({}),
    ))
}

pub(super) fn builtins() -> Vec<ToolDoc> {
    let rows = [
        (
            "read",
            tool_prompts::workspace::READ,
            "path:s offset?:n limit?:n format?:read_format",
            "read",
        ),
        (
            "ls",
            tool_prompts::workspace::LS,
            "path?:s limit?:n",
            "entries:entry[] truncated:b",
        ),
        (
            "find",
            tool_prompts::workspace::FIND,
            "pattern:s path?:s limit?:n",
            "files:s[] truncated:b",
        ),
        (
            "grep",
            tool_prompts::workspace::GREP,
            "pattern:s path?:s glob?:s literal?:b ignore_case?:b context?:n limit?:n",
            "matches:hit[] total_shown:n truncated:b",
        ),
        (
            "hashline_edit",
            tool_prompts::workspace::HASHLINE_EDIT,
            "input:s",
            "path:s tag:s first_changed_line:n edits_applied:n diff:s updated_excerpt:s warnings:s[]",
        ),
        (
            "apply_patch",
            tool_prompts::workspace::APPLY_PATCH,
            "input:s",
            "added:s[] modified:s[] deleted:s[] diff:s truncated:b",
        ),
        (
            "edit",
            tool_prompts::workspace::EDIT,
            "path:s edits:change[]",
            "path:s diff:s first_changed_line:n edits_applied:n",
        ),
        (
            "write",
            tool_prompts::workspace::WRITE,
            "path:s content:s",
            "path:s bytes_written:n created:b",
        ),
    ];
    let mut tools: Vec<_> = rows
        .into_iter()
        .map(|(n, copy, i, o)| {
            documented(
                n,
                None,
                copy,
                object(&format!("{i} project?:s")),
                if o == "read" { ty(o) } else { object(o) },
            )
        })
        .collect();
    let mut bash = documented(
        "bash",
        None,
        tool_prompts::workspace::BASH,
        bash_input(),
        object(
            "output:s output_id:s command:s exit_code:exit command_status:state pipe_exit_code?:exit pipe_status?:pipe_state truncated:b wall_time_ms:n",
        ),
    );
    bash.omit_project_for_single_project = false;
    bash.examples = tool_prompts::workspace::BASH
        .example
        .lines()
        .map(str::to_owned)
        .collect();
    tools.push(bash);
    let mut web_fetch_doc = documented(
        "web_fetch",
        None,
        tool_prompts::workspace::WEB_FETCH,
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
    documented(
        "script.manage",
        Some("script"),
        tool_prompts::workspace::SCRIPT_MANAGE,
        object("action:s script_id?:s"),
        json!({}),
    )
}

pub(in super::super) fn bash_input() -> Value {
    let mut run = object("command:s cwd?:s pipe?:s timeout_ms?:n");
    let mut replay = object("id:s pipe?:s");
    let script = json!({"type":"string","minLength":1,"maxLength":16384,"pattern":r"\S"});
    run["properties"]["command"] = script.clone();
    run["properties"]["pipe"] = script.clone();
    replay["properties"]["pipe"] = script;
    run["properties"]["cwd"] = json!({"type":"string","maxLength":4096});
    run["properties"]["timeout_ms"] = json!({"type":"integer","minimum":1000,"maximum":600000});
    replay["properties"]["id"] = json!({
        "type": "string", "minLength": bash_output::ID_LEN, "maxLength": bash_output::ID_LEN,
        "pattern": bash_output::id_pattern()
    });
    json!({"oneOf":[run,replay]})
}
