use super::{
    ToolError,
    catalog::doc,
    declarations::ToolDoc,
    paths::{PathPolicy, relative},
};
use serde_json::{Value, json};
use std::path::Path;

#[derive(Debug)]
pub(crate) struct CodeDbError(pub String);

pub(crate) trait CodeDbInvoker: Send + Sync {
    async fn invoke(
        &self,
        worktree_root: &Path,
        tool_name: &str,
        args: Value,
    ) -> Result<Value, CodeDbError>;
}

pub(crate) struct UnindexedFallbackInvoker;

pub(crate) fn unindexed_response() -> Value {
    json!({"indexed":false,"hint":"Not indexed yet; use grep, find, and read."})
}

impl CodeDbInvoker for UnindexedFallbackInvoker {
    async fn invoke(&self, _: &Path, _: &str, _: Value) -> Result<Value, CodeDbError> {
        Ok(unindexed_response())
    }
}

fn field(name: &str) -> Value {
    let range = |lo: u64, hi: u64| json!({"type":"integer","minimum":lo,"maximum":hi});
    let string = |lo: usize, hi: usize| json!({"type":"string","minLength":lo,"maxLength":hi});
    match name {
        "path" | "from_path" | "to_path" => string(1, 2048),
        "semantic" => json!({"type":"string","enum":["local"]}),
        "task" => string(3, 1024),
        "query" => string(1, 512),
        "from" | "to" | "name" => string(1, 256),
        "max_tokens" => range(256, 8192),
        "max_results" => range(1, 50),
        "max_hops" => range(1, 24),
        "offset" => range(0, 10_000),
        "line_start" | "line_end" => range(1, 2_000_000),
        _ => json!({"type":"boolean"}),
    }
}

pub(super) fn documents() -> Vec<ToolDoc> {
    let rows = [
        (
            "codedb_context",
            "Find relevant definitions, snippets and neighboring symbols for a task. Local only.",
            &["task"][..],
            &["max_tokens", "semantic"][..],
        ),
        (
            "codedb_explain",
            "Explain a symbol's definition and call sites by exact name.",
            &["name"][..],
            &[][..],
        ),
        (
            "codedb_callpath",
            "Find the shortest resolved call chain from one symbol to another.",
            &["from", "to"][..],
            &["from_path", "to_path", "max_hops"][..],
        ),
        (
            "codedb_list_dir",
            "List an indexed worktree folder. Omit path for the root.",
            &[][..],
            &["path"][..],
        ),
        (
            "codedb_status",
            "Check local worktree scan and index readiness.",
            &[][..],
            &[][..],
        ),
        (
            "codedb_search",
            "Find literal text in visible worktree sources.",
            &["query"][..],
            &["max_results", "offset", "paths_only"][..],
        ),
        (
            "codedb_symbol",
            "Find definitions of a named symbol in this worktree.",
            &["name"][..],
            &["max_results", "body"][..],
        ),
        (
            "codedb_callers",
            "Find call sites of an exact symbol name.",
            &["name"][..],
            &["max_results"][..],
        ),
        (
            "codedb_outline",
            "Inspect the symbols in one worktree-relative file.",
            &["path"][..],
            &["compact", "skeleton"][..],
        ),
        (
            "codedb_read",
            "Read one worktree-relative file, optionally by 1-based inclusive line range.",
            &["path"][..],
            &["line_start", "line_end", "compact"][..],
        ),
    ];
    rows.into_iter().map(|(name,summary,required,optional)| {
        let mut props = json!({"project":{"type":"string"}});
        let mut example = json!({});
        for key in required.iter().chain(optional) { props[*key] = field(key); }
        for key in required {
            example[*key] = json!(match *key {
                "task" => "trace request handling", "path" => "src/main.rs", "query" => "dispatch",
                "from" => "dispatch", "to" => "handle", _ => "Handler",
            });
        }
        doc(name, Some("codedb"), summary,
            "Uses the selected Project's local index. If indexed is false, switch to grep/find/read.",
            &example.to_string(), json!({"type":"object","properties":props,"required":required,"additionalProperties":false}),
            json!({"type":"object","additionalProperties":true}))
    }).collect()
}

pub(super) async fn call<I: CodeDbInvoker>(
    invoker: &I,
    policy: &PathPolicy,
    name: &str,
    mut args: Value,
) -> Result<Value, ToolError> {
    let project = policy.project(args["project"].as_str())?;
    let obj = args.as_object_mut().ok_or("expected an argument object")?;
    obj.remove("project");
    if obj
        .values()
        .filter_map(Value::as_str)
        .any(|s| s.trim().is_empty() || s.contains('\0'))
    {
        return Err("invalid CodeDB string".into());
    }
    for key in ["path", "from_path", "to_path"] {
        if let Some(path) = obj.get(key).and_then(Value::as_str) {
            let directory_root = name == "codedb_list_dir" && path == ".";
            if !directory_root
                && (path.len() > 2048
                    || path.contains(['\\', ':'])
                    || path.chars().any(char::is_control)
                    || path.split('/').count() > 64
                    || path.split('/').any(|n| {
                        matches!(
                            n,
                            "" | "."
                                | ".."
                                | ".git"
                                | ".gitattributes"
                                | ".gitignore"
                                | ".gitmodules"
                                | "codedb.snapshot"
                                | ".sakti"
                                | "CACHEDIR.TAG"
                        ) || n.starts_with(".codedb")
                            || n.starts_with(".env")
                    }))
            {
                return Err("invalid CodeDB worktree path".into());
            }
            relative(Path::new(path))?;
            let _ = policy.resolve_read(path, Some(&project.project_id))?;
        }
    }
    if args["line_end"]
        .as_u64()
        .is_some_and(|end| end < args["line_start"].as_u64().unwrap_or(1))
    {
        return Err("invalid line range".into());
    }
    if name == "codedb_context" {
        args["semantic"] = json!("local");
    }
    invoker
        .invoke(&project.worktree_root, name, args)
        .await
        .map_err(|e| ToolError::from(e.0))
}
