//! One closed registry for discovery and dispatch. Never relay an upstream
//! schema, inline arguments, client metadata, a project selector or a URL.
use super::{
    Failure, Result,
    view::{Manifest, allowed},
};
use serde_json::{Value, json};

struct Tool {
    name: &'static str,
    description: &'static str,
    required: &'static [&'static str],
    optional: &'static [&'static str],
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "codedb_context",
        description: "Find relevant definitions, snippets and neighboring symbols for a task. Local only.",
        required: &["task"],
        optional: &["max_tokens", "semantic"],
    },
    Tool {
        name: "codedb_explain",
        description: "Explain a symbol's definition and call sites by exact name.",
        required: &["name"],
        optional: &[],
    },
    Tool {
        name: "codedb_callpath",
        description: "Find the shortest resolved call chain from one symbol to another.",
        required: &["from", "to"],
        optional: &["from_path", "to_path", "max_hops"],
    },
    Tool {
        name: "codedb_list_dir",
        description: "List an indexed worktree folder. Omit path for the root.",
        required: &[],
        optional: &["path"],
    },
    Tool {
        name: "codedb_status",
        description: "Check local worktree scan and index readiness.",
        required: &[],
        optional: &[],
    },
    Tool {
        name: "codedb_search",
        description: "Find literal text in visible worktree sources.",
        required: &["query"],
        optional: &["max_results", "offset", "paths_only"],
    },
    Tool {
        name: "codedb_symbol",
        description: "Find definitions of a named symbol in this worktree.",
        required: &["name"],
        optional: &["max_results", "body"],
    },
    Tool {
        name: "codedb_callers",
        description: "Find call sites of an exact symbol name.",
        required: &["name"],
        optional: &["max_results"],
    },
    Tool {
        name: "codedb_outline",
        description: "Inspect the symbols in one worktree-relative file.",
        required: &["path"],
        optional: &["compact", "skeleton"],
    },
    Tool {
        name: "codedb_read",
        description: "Read one worktree-relative file, optionally by 1-based inclusive line range.",
        required: &["path"],
        optional: &["line_start", "line_end", "compact"],
    },
];

enum Field {
    Text(usize, usize),
    Path,
    Local,
    Boolean,
    Integer(u64, u64),
}

fn field(key: &str) -> Field {
    match key {
        "path" | "from_path" | "to_path" => Field::Path,
        "semantic" => Field::Local,
        "task" => Field::Text(3, 1024),
        "query" => Field::Text(1, 512),
        "name" | "from" | "to" => Field::Text(1, 256),
        "max_tokens" => Field::Integer(256, 8192),
        "max_results" => Field::Integer(1, 50),
        "max_hops" => Field::Integer(1, 24),
        "offset" => Field::Integer(0, 10_000),
        "line_start" | "line_end" => Field::Integer(1, 2_000_000),
        "compact" | "skeleton" | "body" | "paths_only" => Field::Boolean,
        _ => unreachable!("only static Tool field names"),
    }
}

impl Field {
    fn describe(&self) -> Value {
        match self {
            Self::Text(min, max) => json!({"type":"string","minLength":min,"maxLength":max}),
            Self::Path => json!({"type":"string","minLength":1,"maxLength":2048,
                "description":"Relative to the current worktree; no symlinks or parent steps."}),
            Self::Local => json!({"type":"string","enum":["local"]}),
            Self::Boolean => json!({"type":"boolean"}),
            Self::Integer(min, max) => json!({"type":"integer","minimum":min,"maximum":max}),
        }
    }

    fn accepts(&self, v: &Value, directory: bool) -> bool {
        match *self {
            Self::Text(min, max) => v.as_str().is_some_and(|s| {
                (min..=max).contains(&s.chars().count())
                    && !s.trim().is_empty()
                    && !s.contains('\0')
            }),
            Self::Path => v
                .as_str()
                .is_some_and(|s| allowed(s) || (directory && s == ".")),
            Self::Local => v == "local",
            Self::Boolean => v.is_boolean(),
            Self::Integer(min, max) => v.as_u64().is_some_and(|n| (min..=max).contains(&n)),
        }
    }
}

pub(super) fn list() -> Vec<Value> {
    TOOLS
        .iter()
        .map(|tool| {
            let mut properties = json!({});
            for key in tool.required.iter().chain(tool.optional) {
                properties[*key] = field(key).describe();
            }
            json!({"name":tool.name,"description":tool.description,
            "inputSchema":{"type":"object","properties":properties,
                "additionalProperties":false,"required":tool.required},
            "annotations":{"readOnlyHint":true}})
        })
        .collect()
}

pub(crate) struct Call {
    pub(super) name: &'static str,
    pub(super) args: Value,
}

impl Call {
    pub(crate) fn parse(params: &Value) -> Option<Self> {
        let p = params.as_object()?;
        if p.keys()
            .any(|key| !matches!(key.as_str(), "name" | "arguments" | "_meta"))
        {
            return None;
        }
        let tool = TOOLS.iter().find(|t| params["name"] == t.name)?;
        let mut args = p.get("arguments").cloned().unwrap_or_else(|| json!({}));
        let map = args.as_object()?;
        if tool.required.iter().any(|k| !map.contains_key(*k)) {
            return None;
        }
        for (key, value) in map {
            let key = key.as_str();
            if !(tool.required.contains(&key) || tool.optional.contains(&key))
                || !field(key).accepts(value, tool.name == "codedb_list_dir")
            {
                return None;
            }
        }
        if let Some(end) = args["line_end"].as_u64()
            && end < args["line_start"].as_u64().unwrap_or(1)
        {
            return None;
        }
        if tool.name == "codedb_context" {
            // Hybrid is upstream's default. Never let omission opt into it.
            args["semantic"] = json!("local");
        }
        Some(Self {
            name: tool.name,
            args,
        })
    }

    pub(super) fn check_paths(&self, view: &Manifest) -> Result<()> {
        for key in ["path", "from_path", "to_path"] {
            if let Some(path) = self.args[key].as_str()
                && !view.contains(path, self.name == "codedb_list_dir")
            {
                return Err(Failure::Scope);
            }
        }
        Ok(())
    }
}
