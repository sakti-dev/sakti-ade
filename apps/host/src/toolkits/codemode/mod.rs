#![allow(
    dead_code,
    reason = "Wave 1 Code Mode registry & core bindings; wired by Wave 2 supervisor"
)]

use sakti_runtime_contract::prompts::tools as tool_prompts;

pub(crate) mod approvals;
pub(crate) mod artifacts_http;
pub(crate) mod assessment;
pub(crate) mod catalog;
#[path = "../codedb/binding.rs"]
pub(crate) mod codedb_tools;
pub(crate) mod declarations;
pub(crate) mod formatter;
pub(crate) mod port;
pub(crate) mod roles;
pub(crate) mod supervisor;
#[cfg(test)]
mod tests;

pub(crate) use super::workspace::{Result, ToolError, fs as fs_tools, paths};
use codedb_tools::CodeDbInvoker;
use declarations::{NamespaceDoc, ToolDoc};
use paths::PathPolicy;
use roles::{CodemodeRole, capabilities};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone)]
pub(crate) struct CodemodeRegistry {
    tools: BTreeMap<String, ToolDoc>,
    namespaces: BTreeMap<String, NamespaceDoc>,
    locks: std::sync::Arc<fs_tools::FileLockMap>,
    edits: std::sync::Arc<sakti_hashline_edit::EditStore>,
    index_scope: Option<bool>,
    multiple_projects: bool,
}

impl Default for CodemodeRegistry {
    fn default() -> Self {
        let namespaces = [catalog::ns(
            "codedb",
            tool_prompts::codedb::NAMESPACE_DESCRIPTION,
            tool_prompts::codedb::NAMESPACE_GUIDE,
        )];
        Self {
            tools: catalog::builtins()
                .into_iter()
                .map(|t| (t.name.clone(), t))
                .collect(),
            namespaces: namespaces
                .into_iter()
                .map(|n| (n.name.clone(), n))
                .collect(),
            locks: Default::default(),
            edits: Default::default(),
            index_scope: None,
            multiple_projects: false,
        }
    }
}

impl CodemodeRegistry {
    // Host-owned additive catalog. Discovery is not permission to dispatch MCP.
    // Wave 2 must route these via its independent, per-call capability grant.
    pub(crate) fn register_mcp(&mut self, ns: NamespaceDoc, tools: Vec<ToolDoc>) -> Result<()> {
        let valid = |s: &str| {
            !s.is_empty()
                && s.len() <= 128
                && !s.as_bytes()[0].is_ascii_digit()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        };
        let valid_mcp_member = |ns_name: &str, tool_name: &str| {
            tool_name
                .strip_prefix(&format!("{ns_name}."))
                .is_some_and(valid)
        };
        let mut seen = std::collections::BTreeSet::new();
        if !ns.is_mcp
            || !ns.name.starts_with("mcp_")
            || !valid(&ns.name)
            || self.namespaces.contains_key(&ns.name)
            || tools.iter().any(|t| {
                !t.is_mcp
                    || t.namespace.as_ref() != Some(&ns.name)
                    || !valid_mcp_member(&ns.name, &t.name)
                    || self.tools.contains_key(&t.name)
                    || !seen.insert(t.name.clone())
            })
        {
            return Err("invalid or duplicate MCP catalog".into());
        }
        self.namespaces.insert(ns.name.clone(), ns);
        self.tools
            .extend(tools.into_iter().map(|t| (t.name.clone(), t)));
        Ok(())
    }

    fn visible(&self, role: CodemodeRole) -> impl Iterator<Item = &ToolDoc> {
        let cap = capabilities(role);
        self.tools.values().filter(move |t| {
            if t.is_mcp {
                return cap.allow_additive_native_tools;
            }
            if !cap.allow_read_tools {
                return false;
            }
            match t.name.as_str() {
                "bash" => cap.allow_bash,
                "web_fetch" => cap.allow_web_fetch,
                "edit" | "hashline_edit" | "apply_patch" | "write" => cap.allow_write_tools,
                _ if t.namespace.as_deref() == Some("codedb") => {
                    self.index_scope.unwrap_or(!cap.commit_pinned_only)
                }
                _ => true,
            }
        })
    }

    pub(crate) async fn execute_core_tool<I: CodeDbInvoker>(
        &self,
        policy: &PathPolicy,
        name: &str,
        args: Value,
        index: &I,
    ) -> Result<Value> {
        self.execute_core_guarded(
            policy,
            name,
            args,
            index,
            tokio::sync::watch::channel(false).1,
        )
        .await
    }

    pub(crate) async fn execute_core_guarded<I: CodeDbInvoker>(
        &self,
        policy: &PathPolicy,
        name: &str,
        args: Value,
        index: &I,
        stop: tokio::sync::watch::Receiver<bool>,
    ) -> Result<Value> {
        self.execute_core_leased(policy, name, args, index, stop, None)
            .await
    }

    pub(super) async fn execute_core_leased<I: CodeDbInvoker>(
        &self,
        policy: &PathPolicy,
        name: &str,
        args: Value,
        index: &I,
        mut stop: tokio::sync::watch::Receiver<bool>,
        guard: Option<Box<dyn Send>>,
    ) -> Result<Value> {
        let doc = self
            .visible(policy.role)
            .find(|t| t.name == name && !t.is_mcp)
            .ok_or("not an authorized core binding")?;
        let args = fs_tools::normalize(name, args)?;
        check(&doc.input_schema, &args)?;
        let cancelled = async |stop: &mut tokio::sync::watch::Receiver<bool>| {
            if stop.wait_for(|v| *v).await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        if *stop.borrow() {
            return Err("script stopped".into());
        }
        if name == "bash" {
            let _lease = guard;
            let remaining = supervisor::COMMAND_SCOPE
                .try_with(|c| c.remaining)
                .map_err(|_| ToolError::from("Missing supervised command context"))?;
            return super::workspace::bash::execute(
                &policy.host_data_dir,
                policy,
                &args,
                remaining,
                stop,
            )
            .await;
        }
        if name == "web_fetch" {
            let _lease = guard;
            let remaining = supervisor::COMMAND_SCOPE
                .try_with(|c| c.remaining)
                .unwrap_or(std::time::Duration::from_secs(60));
            return super::workspace::web_fetch::execute(
                &policy.host_data_dir,
                policy,
                &args,
                remaining,
                stop,
            )
            .await;
        }
        if doc.namespace.as_deref() == Some("codedb") {
            return tokio::select! { biased;
                _ = cancelled(&mut stop) => Err("script stopped".into()),
                result = codedb_tools::call(index, policy, name, args) => result,
            };
        }
        let locks = tokio::select! { biased;
            _ = cancelled(&mut stop) => return Err("script stopped".into()),
            held = self.locks.acquire(policy, name, &args) => held?,
        };
        let policy = policy.clone();
        let name = name.to_owned();
        let edits = self.edits.clone();
        tokio::task::spawn_blocking(move || {
            // Own guards in the blocking job. A dropped caller must not unlock a mutation mid-write.
            let _lease = guard;
            let held = locks;
            if *stop.borrow() {
                return Err("script stopped".into());
            }
            fs_tools::execute(&policy, &name, &args, &held, &edits)
        })
        .await
        .map_err(|_| ToolError::from("Host binding interrupted"))?
    }
}

// Closed schemas for built-in arguments only; reject unknown keys before IO.
pub(super) fn check(schema: &Value, v: &Value) -> Result<()> {
    if let Some(arms) = schema["oneOf"].as_array() {
        return if arms.iter().filter(|arm| check(arm, v).is_ok()).count() == 1 {
            Ok(())
        } else {
            Err("expected exactly one supported argument shape".into())
        };
    }
    let valid = match schema["type"].as_str() {
        Some("object") => {
            let m = v.as_object().ok_or("expected an object")?;
            let props = &schema["properties"];
            if schema["required"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|k| !m.contains_key(k.as_str().unwrap_or("")))
            {
                return Err("missing required argument".into());
            }
            for (k, v) in m {
                check(props.get(k).ok_or("unknown argument")?, v)?;
            }
            true
        }
        Some("array") => {
            for val in v.as_array().ok_or("expected an array")? {
                check(&schema["items"], val)?;
            }
            true
        }
        Some("string") => v.as_str().is_some_and(|s| {
            s.chars().count() >= schema["minLength"].as_u64().unwrap_or(0) as usize
                && s.chars().count() <= schema["maxLength"].as_u64().unwrap_or(u64::MAX) as usize
                && schema["enum"]
                    .as_array()
                    .is_none_or(|vals| vals.contains(v))
        }),
        Some("integer") => v.as_u64().is_some_and(|n| {
            n >= schema["minimum"].as_u64().unwrap_or(0)
                && n <= schema["maximum"].as_u64().unwrap_or(u64::MAX)
        }),
        Some("boolean") => v.is_boolean(),
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err("invalid argument value".into())
    }
}
