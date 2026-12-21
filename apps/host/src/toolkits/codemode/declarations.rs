use super::{
    CodemodeRegistry,
    roles::{CodemodeRole, capabilities},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const CODEMODE_TOOL_NAME: &str = "sakti_codemode";
pub(crate) const CODEMODE_TOOL_DESCRIPTION: &str = "Run a sandboxed async JavaScript body: {code, label?, timeout_ms?, max_output_tokens?}. Use label for a short description of the work shown in chat. Inside code, call workspace bindings as name(args) or group.name(args). Discover signatures and examples via api(), emit text(), console.* or return, finish with exit(), and keep scratch values with store()/load(). The JavaScript sandbox has no direct filesystem or process access.";
pub(crate) fn codemode_tool_input_schema() -> Value {
    super::catalog::object("code:s label?:s timeout_ms?:n max_output_tokens?:n")
}

#[derive(Clone)]
pub(crate) struct NamespaceDoc {
    pub name: String,
    pub summary: String,
    pub guide: Option<String>,
    pub is_mcp: bool,
}

#[derive(Clone)]
pub(crate) struct ToolDoc {
    pub name: String,
    pub namespace: Option<String>,
    pub summary: String,
    pub guidelines: Vec<String>,
    pub examples: Vec<String>,
    pub input_schema: Value,
    pub output_schema: Value,
    pub mcp_annotations: Option<Value>,
    pub is_mcp: bool,
    pub inline_eligible: bool,
    pub omit_project_for_single_project: bool,
}

fn ident(s: &str) -> bool {
    !s.is_empty()
        && !s.as_bytes()[0].is_ascii_digit()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn prop(s: &str) -> String {
    if ident(s) {
        s.into()
    } else {
        json!(s).to_string()
    }
}
const UNKNOWN: &str = "unknown";
const SCHEMA_BUDGET: usize = 16_000;
const NS_BUDGET: usize = 6_000;
const MCP: &str = "type McpContent = { type: 'text'; text: string } | { type: 'image' | 'audio'; data: string; mimeType: string } | { type: 'resource_link'; uri: string; name: string; mimeType?: string } | { type: 'resource'; resource: { uri: string; mimeType?: string; text?: string; blob?: string } };";
const MCP_RESULT: &str =
    "type CallToolResult<T> = { content: McpContent[]; structuredContent?: T; isError?: boolean };";
const MCP_HINT: &str = "Check res.isError; prefer res.structuredContent when present, else join text blocks from res.content.";

#[derive(Default, Clone)]
pub(crate) struct TypeWriter {
    defs: BTreeMap<String, String>,
    identities: BTreeMap<String, String>,
}

impl TypeWriter {
    pub(crate) fn schema(&mut self, schema: &Value) -> String {
        let encoded = schema.to_string();
        if encoded.len() > SCHEMA_BUDGET {
            return UNKNOWN.into();
        }
        let mut next = self.clone();
        let mut fuel = SCHEMA_BUDGET;
        let t = next.walk(schema, schema, None, &mut fuel, 0);
        let extra = next
            .defs
            .iter()
            .filter(|(k, _)| !self.defs.contains_key(*k))
            .map(|(k, v)| k.len() + v.len() + 10)
            .sum::<usize>();
        if fuel == 0 || t.len() + extra > SCHEMA_BUDGET {
            return UNKNOWN.into();
        }
        *self = next;
        t
    }

    fn walk(
        &mut self,
        s: &Value,
        root: &Value,
        alias: Option<&str>,
        fuel: &mut usize,
        depth: usize,
    ) -> String {
        if *fuel == 0 || depth >= 48 {
            return UNKNOWN.into();
        }
        *fuel -= 1;
        if let Some(ptr) = s["$ref"].as_str().and_then(|r| r.strip_prefix('#')) {
            if !(ptr.starts_with("/$defs/") || ptr.starts_with("/definitions/")) {
                return UNKNOWN.into();
            }
            return root.pointer(ptr).map_or_else(
                || UNKNOWN.into(),
                |v| self.walk(v, root, ptr.rsplit('/').next(), fuel, depth + 1),
            );
        }
        let title = s["title"].as_str().or(alias).filter(|t| ident(t));
        let name = title.map(|t| {
            let identity = format!("{}|{}", s, root); // Prevent alias reuse with a different $defs context.
            let mut n = t.to_owned();
            let mut i = 1;
            while matches!(n.as_str(), "CallToolResult" | "McpContent")
                || self.identities.get(&n).is_some_and(|a| a != &identity)
            {
                i += 1;
                n = format!("{t}{i}");
            }
            (n, identity)
        });
        if let Some((n, id)) = &name {
            if self.identities.contains_key(n) {
                return n.clone();
            }
            self.identities.insert(n.clone(), id.clone()); // recursive ref
        }
        let mut rec = |v: &Value| self.walk(v, root, None, fuel, depth + 1);
        let body = if let Some(en) = s["enum"].as_array() {
            en.iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join(" | ")
        } else if let Some((alts, sep)) = [("oneOf", " | "), ("anyOf", " | "), ("allOf", " & ")]
            .into_iter()
            .find_map(|(k, sep)| s[k].as_array().map(|v| (v, sep)))
        {
            format!(
                "({})",
                alts.iter().map(&mut rec).collect::<Vec<_>>().join(sep)
            )
        } else if let Some(types) = s["type"].as_array() {
            types
                .iter()
                .map(|t| {
                    let mut copy = s.clone();
                    copy["type"] = t.clone();
                    copy.as_object_mut().expect("schema object").remove("title");
                    rec(&copy)
                })
                .collect::<Vec<_>>()
                .join(" | ")
        } else {
            match s["type"].as_str() {
                Some("string") => "string".into(),
                Some("boolean") => "boolean".into(),
                Some("integer" | "number") => "number".into(),
                Some("null") => "null".into(),
                Some("array") => format!("Array<{}>", rec(&s["items"])),
                Some("object") => {
                    let mut fields = Vec::new();
                    if let Some(props) = s["properties"].as_object() {
                        for (k, v) in props {
                            let req = s["required"]
                                .as_array()
                                .is_some_and(|r| r.iter().any(|v| v == k.as_str()));
                            fields.push(format!(
                                "{}{}: {}",
                                prop(k),
                                if req { "" } else { "?" },
                                rec(v)
                            ));
                        }
                    }
                    if s["additionalProperties"] != false {
                        fields.push(format!(
                            "[key: string]: {}",
                            rec(&s["additionalProperties"])
                        ));
                    }
                    format!("{{ {} }}", fields.join("; "))
                }
                _ => UNKNOWN.into(),
            }
        };
        *fuel = fuel.saturating_sub(body.len());
        if let Some((name, _)) = name {
            self.defs.insert(name.clone(), body);
            name
        } else {
            body
        }
    }
}

impl ToolDoc {
    fn signature(&self, role: CodemodeRole, writer: &mut TypeWriter) -> String {
        let mut input = self.input_schema.clone();
        if self.omit_project_for_single_project && capabilities(role).single_project {
            if let Some(props) = input["properties"].as_object_mut() {
                props.remove("project");
            }
            if let Some(req) = input["required"].as_array_mut() {
                req.retain(|s| s != "project");
            }
        }
        let i = writer.schema(&input);
        let mut o = writer.schema(&self.output_schema);
        if self.is_mcp {
            o = format!("CallToolResult<{o}>");
        }
        format!("{}(args: {i}): Promise<{o}>", self.name)
    }
}

fn render(tools: &[&ToolDoc], role: CodemodeRole, full: bool) -> String {
    let mut w = TypeWriter::default();
    let mut lines = Vec::new();
    let mcp = tools.iter().any(|t| t.is_mcp);
    for t in tools {
        lines.push(format!("{} // {}", t.signature(role, &mut w), t.summary));
        if full {
            lines.extend(t.guidelines.iter().chain(&t.examples).cloned());
            if let Some(a) = &t.mcp_annotations {
                lines.push(format!("MCP annotations: {a}"));
            }
        }
    }
    if mcp {
        lines.push(MCP_HINT.into());
    }
    let mut types = Vec::new();
    if mcp {
        types.extend([MCP.into(), MCP_RESULT.into()]);
    }
    types.extend(w.defs.into_iter().map(|(k, v)| format!("type {k} = {v};")));
    types.extend(lines);
    types.join("\n")
}

fn namespace(n: &NamespaceDoc, tools: &[&ToolDoc], role: CodemodeRole) -> String {
    let guide = n.guide.as_deref().unwrap_or(&n.summary);
    for full in [true, false] {
        let result = format!("{}\n{}", guide, render(tools, role, full));
        if result.chars().count() <= NS_BUDGET {
            return result;
        }
    }
    let mut index = format!("{}\n", n.name);
    let hint = "Call api(\"tool_name\") for full signature and examples.";
    for t in tools {
        let row = format!(
            "{}: {}\n",
            t.name,
            t.summary.chars().take(110).collect::<String>()
        );
        if index.chars().count() + row.chars().count() + hint.len() + 4 > NS_BUDGET {
            index.push_str("…\n");
            break;
        }
        index.push_str(&row);
    }
    index.push_str(hint);
    index
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<_> = b.chars().take(100).collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().take(100).enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let old = row[j + 1];
            row[j + 1] = (old + 1).min(row[j] + 1).min(prev + usize::from(x != *y));
            prev = old;
        }
    }
    row[b.len()]
}

impl CodemodeRegistry {
    pub(crate) fn handle_api_call(
        &self,
        role: CodemodeRole,
        args: &[Value],
    ) -> Result<String, String> {
        self.render_api_call(role, args, self.visible(role).collect())
    }

    pub(super) fn handle_granted_api_call(
        &self,
        role: CodemodeRole,
        args: &[Value],
    ) -> Result<String, String> {
        self.render_api_call(role, args, self.tools.values().collect())
    }

    fn render_api_call(
        &self,
        role: CodemodeRole,
        args: &[Value],
        tools: Vec<&ToolDoc>,
    ) -> Result<String, String> {
        let groups: BTreeMap<_, Vec<_>> = tools
            .iter()
            .filter_map(|t| t.namespace.as_deref().map(|ns| (ns, *t)))
            .fold(BTreeMap::new(), |mut m, (k, t)| {
                m.entry(k).or_insert_with(Vec::new).push(t);
                m
            });
        if args.is_empty() {
            let mut lines: Vec<_> = tools
                .iter()
                .filter(|t| t.namespace.is_none())
                .map(|t| format!("{}: {}", t.name, t.summary))
                .collect();
            for (n, t) in groups {
                lines.push(format!(
                    "{} ({}): {}",
                    n,
                    t.len(),
                    self.namespaces[n].summary
                ));
            }
            lines.push("Call api(\"namespace\") or api(\"tool_name\") for TypeScript signatures & examples.".into());
            return Ok(lines.join("\n"));
        }
        if let [q] = args
            && q.is_object()
        {
            let query = q["query"]
                .as_str()
                .ok_or("query must be a string")?
                .to_lowercase();
            let terms: Vec<_> = query.split_whitespace().collect();
            let limit = q["limit"].as_u64().unwrap_or(8).min(25) as usize;
            let mut ranked = Vec::new();
            for t in tools {
                let ns = t.namespace.as_deref().unwrap_or("");
                if q["namespace"].as_str().is_some_and(|v| v != ns) {
                    continue;
                }
                let fields = [
                    (t.name.to_lowercase(), 8),
                    (ns.to_lowercase(), 4),
                    (t.summary.to_lowercase(), 2),
                    (t.guidelines.join(" ").to_lowercase(), 1),
                ];
                let score: usize = terms
                    .iter()
                    .map(|term| {
                        fields
                            .iter()
                            .filter(|(s, _)| s.contains(*term))
                            .map(|(_, w)| *w)
                            .sum::<usize>()
                    })
                    .sum();
                if score > 0 {
                    ranked.push((std::cmp::Reverse(score), &t.name, t));
                }
            }
            ranked.sort_by_key(|(s, n, _)| (*s, *n));
            return Ok(render(
                &ranked
                    .iter()
                    .take(limit)
                    .map(|(_, _, t)| *t)
                    .collect::<Vec<_>>(),
                role,
                false,
            ));
        }
        let mut sections = Vec::new();
        let mut named = Vec::new();
        for arg in args {
            let s = arg.as_str().ok_or("expected tool or namespace names")?;
            if let Some(t) = groups.get(s) {
                sections.push(namespace(&self.namespaces[s], t, role));
            } else if let Some(t) = tools.iter().find(|t| t.name == s) {
                named.push(*t);
            } else {
                let mut candidates: Vec<_> = tools
                    .iter()
                    .map(|t| t.name.as_str())
                    .chain(groups.keys().copied())
                    .collect();
                candidates.sort_by_key(|n| (distance(s, n), *n));
                sections.push(format!(
                    "Unknown name {s:?}. Closest: {}",
                    candidates
                        .into_iter()
                        .take(3)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        if !named.is_empty() {
            sections.push(render(&named, role, true));
        }
        Ok(sections.join("\n\n"))
    }

    pub(crate) fn render_prompt_instructions(
        &self,
        role: CodemodeRole,
        transport_tool_name: &str,
    ) -> String {
        use CodemodeRole::*;
        let transport = if transport_tool_name.is_empty() {
            CODEMODE_TOOL_NAME
        } else {
            transport_tool_name
        };
        let playbook = match role {
            Captain => {
                "Select relevant Projects; prefer an explore subagent for deep dives when orchestration is available."
            }
            ProjectOnboarding => {
                "Edit the isolated onboarding worktree. When available, call onboarding.ready to present the review, not to self-approve."
            }
            LeaderSpecify => "Prepare the proposal; changes to scope require the human's approval.",
            LeaderBuild => {
                "Keep edits within assigned worktrees and the approved Build. Inspect a rejected Transition Gate before retrying."
            }
            LeaderDone => {
                "Summarize delivered work. Read only; do not reopen or edit a finished Build."
            }
            BuildWorker => "Implement only the assigned Work Slice in its worktree.",
            Verify => {
                "Commit-pinned read-only. Inspect only the assigned immutable review snapshots, never HEAD or external paths."
            }
            SubagentExplore => {
                "Read-only exploration. Use only assigned Projects and explicit external paths."
            }
            SubagentGeneral => "Reason from supplied context. No workspace or workflow tools.",
            Assessment => {
                "Assess only the supplied evidence. Submit an advisory result with the scoped Host function when supported by the evidence."
            }
        };
        let visible: Vec<_> = self.visible(role).collect();
        let caps = capabilities(role);
        let hot: Vec<_> = visible
            .iter()
            .copied()
            .filter(|t| t.inline_eligible && caps.hot_inline_tools.contains(&t.name.as_str()))
            .filter(|t| !caps.allow_bash || !matches!(t.name.as_str(), "find" | "grep"))
            .collect();
        let mut rules = hot
            .iter()
            .filter_map(|t| t.guidelines.first().map(|g| format!("{}: {g}", t.name)))
            .collect::<Vec<_>>()
            .join("\n");
        let has_codedb = visible.iter().any(|t| t.name == "codedb.context");
        if has_codedb {
            rules.push_str(concat!(
                "\nCode discovery with CodeDB\n",
                "1. Ask one concrete question per lookup. Include any known route, error, symbol, or path. ",
                "For example, ask where the Host registers HTTP routes. Investigate build commands or tests separately.\n",
                "2. Choose the lookup based on what you know. Use codedb.context for unfamiliar behavior ",
                "when you still need an entry point. Use codedb.explain for a known symbol's definition ",
                "or callers. Use codedb.callpath to trace between two known points. Read a known file ",
                "directly, and use ls when you need an actual directory listing.\n",
                "3. Check what the result gives you. A relevant file, symbol, caller, or call path gives ",
                "you a place to look next. If the matches are unrelated, narrow the question using a ",
                "concrete anchor or inspect one likely entry point. Use find or grep for literal lookups ",
                "or gaps in the index, and continue with granted file tools if CodeDB is unavailable.\n",
                "4. Read the relevant source or configuration before making claims about what runs. ",
                "Use api() inside Code Mode for exact signatures and examples. Stay within the assigned ",
                "Project and use the pinned snapshot when the grant is pinned.",
            ));
        } else if visible.iter().any(|t| t.name == "read") {
            rules.push_str("\nRead known files directly. Use ls for exact directory contents and find or grep for literal lookups when offered.");
        }
        let namespaces: BTreeSet<_> = visible
            .iter()
            .filter_map(|t| t.namespace.as_deref())
            .collect();
        let examples = if has_codedb {
            let project = if caps.single_project {
                ""
            } else {
                "project: '<selected Project ID>', "
            };
            format!(
                "const context = await codedb.context({{{project}task: 'Where does the Host register HTTP routes? Return the relevant file and symbol.', max_tokens: 2500}});\ntext(context);"
            )
        } else {
            "text(await api());".into()
        };
        let deferred = caps
            .deferred_namespaces
            .iter()
            .copied()
            .filter(|n| !namespaces.contains(n))
            .collect::<Vec<_>>();
        format!(
            "Code Mode via {transport}: {playbook}\nCall Sakti tools through {transport}. Pass an async JavaScript body in code and a short activity title in label. Inside the body, await bare workspace or grouped functions from the live catalog. Use api() to list functions, api(\"group\") for a namespace or api(\"group.function\") for one signature and its examples. Use text(result) or return result to see the response. Read the Host receipt before reporting a state change.\n{examples}\n{}\n{rules}\nAvailable namespaces: {}. Reserved (not callable this turn): {}.",
            render(&hot, role, false),
            namespaces.into_iter().collect::<Vec<_>>().join(", "),
            deferred.join(", ")
        )
    }
}
