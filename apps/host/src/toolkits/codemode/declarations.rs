use super::{
    CodemodeRegistry,
    roles::{CodemodeRole, capabilities},
};
use sakti_runtime_contract::prompts::tools::{
    codedb,
    codemode::{self as prompt, DiscoveryExample, TurnGuide, playbooks},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const CODEMODE_TOOL_NAME: &str = "sakti_codemode";
pub(crate) use sakti_runtime_contract::prompts::tools::codemode::DESCRIPTION as CODEMODE_TOOL_DESCRIPTION;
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
fn safe_selector(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':' | b'.'))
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
            // TypeScript's ordinary object union permits mixed object literals:
            // {command, id} could otherwise type-check against Bash's two arms.
            // Mark sibling-only fields impossible for a closed object oneOf.
            // The executor still validates the authoritative JSON schema.
            let closed = s["oneOf"].is_array()
                && alts.len() <= 8
                && alts.iter().all(|a| {
                    a["type"] == "object"
                        && a["additionalProperties"] == false
                        && a["properties"].is_object()
                });
            let keys: BTreeSet<_> = if closed {
                alts.iter()
                    .filter_map(|a| a["properties"].as_object())
                    .flat_map(|p| p.keys())
                    .collect()
            } else {
                BTreeSet::new()
            };
            let arms = alts
                .iter()
                .map(|a| {
                    let ty = rec(a);
                    let forbidden = keys
                        .iter()
                        .take(if keys.len() <= 48 { keys.len() } else { 0 })
                        .filter(|k| a["properties"].get(k.as_str()).is_none())
                        .map(|k| format!("{}?: never", prop(k)))
                        .collect::<Vec<_>>();
                    if forbidden.is_empty() {
                        ty
                    } else {
                        format!("({ty} & {{ {} }})", forbidden.join("; "))
                    }
                })
                .collect::<Vec<_>>();
            format!("({})", arms.join(sep))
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
    fn signature(&self, single_project: bool, writer: &mut TypeWriter) -> String {
        let mut input = self.input_schema.clone();
        if self.omit_project_for_single_project && single_project {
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

// ToolCopy sources contain either argument objects or direct JS calls. Preserve
// authored examples (including MCP notes), but present each real call as a
// complete async body rather than inventing a second `tools.*` API.
fn examples(tool: &ToolDoc) -> Vec<String> {
    let name = &tool.name;
    if tool.examples.is_empty() {
        let no_fields = tool.input_schema["properties"]
            .as_object()
            .is_some_and(|p| p.is_empty());
        if no_fields {
            return vec![format!("return text(await {name}({{}}));")];
        }
        // Some workflow actions consume an approved, turn-specific payload.
        // Do not invent revisions or reuse a scratch value from an older turn.
        return vec![format!(
            "Use the reviewed arguments for this action in the same script:\nconst args = undefined; // replace with the current argument object\nif (!args) return text(\"Prepare current task arguments first.\");\nreturn text(await {name}(args));"
        )];
    }
    tool.examples
        .iter()
        .map(|e| {
            let e = e.trim();
            if e.starts_with("text(") {
                format!("return {e}")
            } else if e.starts_with(&format!("await {name}(")) {
                format!("return text({});", e.trim_end_matches(';'))
            } else if e.starts_with('{') && e.ends_with('}') {
                format!("return text(await {name}({e}));")
            } else {
                e.to_owned()
            }
        })
        .collect()
}

fn render(tools: &[&ToolDoc], single_project: bool, full: bool) -> String {
    let mut w = TypeWriter::default();
    let mut lines = Vec::new();
    let mcp = tools.iter().any(|t| t.is_mcp);
    for t in tools {
        lines.push(format!(
            "{} // {}",
            t.signature(single_project, &mut w),
            t.summary
        ));
        if full {
            lines.extend(t.guidelines.iter().cloned());
            lines.extend(examples(t));
            if let Some(a) = &t.mcp_annotations {
                lines.push(format!("MCP annotations: {a}"));
            }
        }
    }
    if mcp {
        lines.push(prompt::MCP_RESULT_GUIDE.into());
    }
    let mut types = Vec::new();
    if mcp {
        types.extend([MCP.into(), MCP_RESULT.into()]);
    }
    types.extend(w.defs.into_iter().map(|(k, v)| format!("type {k} = {v};")));
    types.extend(lines);
    types.join("\n")
}

fn namespace(n: &NamespaceDoc, tools: &[&ToolDoc], single_project: bool) -> String {
    let guide = n.guide.as_deref().unwrap_or(&n.summary);
    for full in [true, false] {
        let result = format!("{}\n{}", guide, render(tools, single_project, full));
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
    fn omit_project(&self, role: CodemodeRole) -> bool {
        capabilities(role).single_project && !self.multiple_projects
    }

    /// A per-delivery view, never a dispatch grant. Call on the source registry
    /// already filtered for the session, and pass only this grant's domain docs.
    /// No filesystem data, serialized grant, or process environment is consulted.
    pub(crate) fn model_catalog_view(
        &self,
        role: CodemodeRole,
        domain_docs: &[ToolDoc],
    ) -> BTreeMap<String, String> {
        use sha2::{Digest, Sha256};
        self.visible(role).filter(|t| !t.is_mcp).chain(domain_docs.iter()).map(|t| {
            let mut line = render(&[t], self.omit_project(role), true);
            if let Some(ns) = t.namespace.as_ref().and_then(|n| self.namespaces.get(n)) {
                line.push_str(&format!("\n{}: {}", ns.name, ns.summary));
                if let Some(guide) = &ns.guide {
                    line.push('\n');
                    line.push_str(guide);
                }
            }
            // Bound rows without overlooking a late rule/example/definition change.
            if line.chars().count() > 950 {
                let revision = format!("{:x}", Sha256::digest(line.as_bytes()));
                let sig = render(&[t], self.omit_project(role), false);
                let heading = if sig.chars().count() <= 620 {
                    sig
                } else {
                    let call = t.signature(self.omit_project(role), &mut TypeWriter::default());
                    if call.chars().count() <= 620 {
                        call
                    } else {
                        format!("{}: {}", t.name, t.summary.chars().take(100).collect::<String>())
                    }
                };
                let example = examples(t).into_iter().find(|e|
                    e.starts_with("return text(") && e.chars().count() <= 230
                ).map(|e| format!("\n{e}")).unwrap_or_default();
                line = format!("{heading}{example}\nSee api({}) for complete signature and usage [rev {}].",
                    json!(t.name), &revision[..16]);
            }
            (t.name.clone(), line)
        }).collect()
    }

    /// Project examples only on a disposable discovery registry sampled for
    /// this lookup, not on the persistent catalog. A virtual cwd is never an
    /// in-shell path. Presentation is not used to choose the dispatch mount.
    pub(super) fn project_examples(&mut self, policy: &super::paths::PathPolicy) {
        self.multiple_projects = policy.projects.len() > 1;
        if self.tools.contains_key("bash") {
            let dirs = policy.bash_workdirs();
            if dirs.choices.is_empty() {
                self.tools.remove("bash");
            } else if let Some(bash) = self.tools.get_mut("bash") {
                if let Some(default) = dirs.default_cwd {
                    bash.guidelines.push(format!(
                        "Current default cwd: {}. Omit cwd to use it.",
                        json!(default)
                    ));
                } else {
                    let choices = dirs
                        .choices
                        .iter()
                        .map(|d| json!(d.cwd).to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    bash.guidelines.push(format!(
                        "Current cwd choices (choose the relevant worktree): {choices}."
                    ));
                    let field = format!("cwd: {}, ", json!(dirs.choices[0].cwd));
                    for e in &mut bash.examples {
                        // Edit only the object literal of authored command calls. Never
                        // offer cwd on the id arm or rewrite strings in a shell program.
                        if let Some((before, after)) = e.split_once('{')
                            && after.trim_start().starts_with("command:")
                        {
                            *e = format!("{before}{{{field}{after}");
                        }
                    }
                }
            }
        }
        if self.multiple_projects {
            let Some(id) = policy
                .projects
                .iter()
                .map(|p| &p.project_id)
                .filter(|id| safe_selector(id))
                .min()
            else {
                return;
            };
            for t in self.tools.values_mut().filter(|t| {
                t.omit_project_for_single_project
                    && t.input_schema["properties"].get("project").is_some()
            }) {
                // The shared workspace/CodeDB ToolCopy factory owns this syntax;
                // skip unrelated domain examples or explicit project selections.
                let prefix = format!("text(await {}({{", t.name);
                for e in &mut t.examples {
                    if let Some(body) = e.strip_prefix(&prefix)
                        && !body.contains("project:")
                        && !body.contains("\"project\":")
                    {
                        let comma = if body.trim_start().starts_with('}') {
                            ""
                        } else {
                            ", "
                        };
                        *e = format!("{prefix}project: {}{comma}{body}", json!(id));
                    }
                }
            }
        }
    }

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
                self.omit_project(role),
                false,
            ));
        }
        let mut sections = Vec::new();
        let mut named = Vec::new();
        for arg in args {
            let s = arg.as_str().ok_or("expected tool or namespace names")?;
            if let Some(t) = groups.get(s) {
                sections.push(namespace(&self.namespaces[s], t, self.omit_project(role)));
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
            sections.push(render(&named, self.omit_project(role), true));
        }
        Ok(sections.join("\n\n"))
    }

    pub(crate) fn render_prompt_instructions(
        &self,
        role: CodemodeRole,
        transport_tool_name: &str,
    ) -> String {
        self.render_granted_prompt_instructions(role, transport_tool_name, &[], None)
    }

    pub(crate) fn render_granted_prompt_instructions(
        &self,
        role: CodemodeRole,
        transport_tool_name: &str,
        domain_docs: &[ToolDoc],
        example_project: Option<&str>,
    ) -> String {
        use CodemodeRole::*;
        let transport = if transport_tool_name.is_empty() {
            CODEMODE_TOOL_NAME
        } else {
            transport_tool_name
        };
        let playbook = match role {
            Captain => playbooks::CAPTAIN,
            ProjectOnboarding => playbooks::ONBOARDING,
            LeaderSpecify => playbooks::SPECIFY,
            LeaderBuild => playbooks::BUILD,
            LeaderDone => playbooks::DONE,
            BuildWorker => playbooks::WORKER,
            Verify => playbooks::VERIFY,
            SubagentExplore => playbooks::EXPLORE,
            SubagentGeneral => playbooks::GENERAL,
            Assessment => playbooks::ASSESSMENT,
        };
        let visible: Vec<_> = self.visible(role).chain(domain_docs).collect();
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
            rules.push_str(codedb::DISCOVERY_GUIDE);
        } else if visible.iter().any(|t| t.name == "read") {
            rules.push_str(prompt::FILE_DISCOVERY_FALLBACK);
        }
        let namespaces: BTreeSet<_> = visible
            .iter()
            .filter_map(|t| t.namespace.as_deref())
            .collect();
        let selector = example_project
            .filter(|id| safe_selector(id))
            .map(|id| json!(id).to_string());
        let discovery = if has_codedb && (self.omit_project(role) || selector.is_some()) {
            DiscoveryExample::CodeDb {
                project: if self.omit_project(role) {
                    None
                } else {
                    selector.as_deref()
                },
            }
        } else {
            DiscoveryExample::CatalogOnly
        };
        let deferred = caps
            .deferred_namespaces
            .iter()
            .copied()
            .filter(|n| !namespaces.contains(n))
            .collect::<Vec<_>>();
        prompt::turn_guide(TurnGuide {
            transport,
            playbook,
            discovery,
            file_pair: visible.iter().any(|t| t.name == "read")
                && visible.iter().any(|t| t.name == "ls"),
            declarations: &render(&hot, self.omit_project(role), false),
            rules: &rules,
            namespaces: &namespaces.into_iter().collect::<Vec<_>>().join(", "),
            deferred_namespaces: &deferred.join(", "),
        })
    }
}
