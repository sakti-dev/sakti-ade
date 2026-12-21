//! Attempt-owned Vibe Worker snapshots and ACP resume negotiation.
use super::super::super::{Harnesses, acp::Rpc, disk, registry, roles, toolkits};
use super::plan::{self, Guard};
use crate::plan::native::Checkpoint;
use crate::worker_execution::{
    WorkerRun,
    native_resume::{Request, Response, Verified, evidence, matches_store, token},
};
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs, path::Path};
use tokio::process::Command;
use uuid::Uuid;

const ADAPTER: &str = "mistral-vibe";
const OPTION: &str = "thinking";
const SNAPSHOT_FILE: &str = "vibe-checkpoint.json";
const SERIALIZED_LIMIT: u64 = 16 * 1024 * 1024;

pub(crate) fn vibe_worker_checkpoint(host: &Harnesses, run: &WorkerRun) -> Option<Verified> {
    if run.selection.profile_id.is_some() || !roles::worker_available(host, ADAPTER) {
        return None;
    }
    let root = host.root();
    let record = registry::get(ADAPTER)?;
    let executable = roles::candidates(&root, record, Some(roles::Route::Worker))
        .ok()?
        .into_iter()
        .next()?;
    let runtime = roles::runtime(record, &[&executable]).ok()?;
    let config = &run.selection.configuration;
    let profile = root.join("vibe-home");
    if profile.exists() && plan::resumable_profile(&profile).ok().flatten().is_none() {
        return None;
    }
    Some(Verified {
        install: Sha256::digest(runtime.as_bytes()).into(),
        policy: evidence::codemode_policy(
            run,
            ADAPTER,
            OPTION,
            config.model.as_deref()?,
            config.options.get(OPTION)?,
        )?,
        requires_principal: true,
        first_session_pending: true,
        session: |run, store, id| checkpoint(run, store, id).is_some(),
        missing: |run, store, id| {
            matches_store(run, store)
                && valid_id(id)
                && fs::symlink_metadata(store.join(SNAPSHOT_FILE))
                    .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
        },
    })
}

fn valid_id(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|parsed| !parsed.is_nil() && parsed.to_string() == id)
}

fn checkpoint(run: &WorkerRun, store: &Path, id: &str) -> Option<Checkpoint> {
    if !matches_store(run, store) || !valid_id(id) {
        return None;
    }
    let path = store.join(SNAPSHOT_FILE);
    let raw = super::read_profile(&path, SERIALIZED_LIMIT).ok()??;
    let saved: Checkpoint = serde_json::from_str(&raw).ok()?;
    if saved.session_id != id
        || saved.selection != run.selection
        || saved.effective_model != run.selection.configuration.model
        || saved.profile.len() != 64
        || !saved.profile.bytes().all(|ch| ch.is_ascii_hexdigit())
    {
        return None;
    }
    plan::validate(&saved.vibe_session.as_ref()?.files, &store.join("cwd"), id).ok()?;
    snapshot_configuration(&saved).then_some(saved)
}

fn snapshot_configuration(saved: &Checkpoint) -> bool {
    let check = || {
        let files = &saved.vibe_session.as_ref()?.files;
        let current = serde_json::from_str::<evidence::Unique>(files.get("CURRENT")?)
            .ok()?
            .0;
        let generation = current["generation"].as_str()?;
        let runtime = serde_json::from_str::<evidence::Unique>(
            files.get(&format!("generations/{generation}/runtime-state.json"))?,
        )
        .ok()?
        .0;
        let metadata = &runtime["session_metadata"];
        let config = &saved.selection.configuration;
        Some(
            runtime["storage_lifetime"] == "persistent"
                && metadata["active_model"].as_str() == config.model.as_deref()
                && metadata["reasoning_effort"].as_str()
                    == config.options.get(OPTION).map(String::as_str),
        )
    };
    check() == Some(true)
}

pub(crate) fn results(run: &WorkerRun, store: &Path, id: &str) -> Option<BTreeSet<String>> {
    let saved = checkpoint(run, store, id)?;
    settled_results(&saved.vibe_session?.files, id)
}

fn settled_results(
    files: &std::collections::BTreeMap<String, String>,
    id: &str,
) -> Option<BTreeSet<String>> {
    let read = |path: &str| {
        serde_json::from_str::<evidence::Unique>(files.get(path)?)
            .ok()
            .map(|v| v.0)
    };
    let current = read("CURRENT")?;
    let generation = current["generation"].as_str()?;
    let manifest = read(&format!("generations/{generation}/manifest.json"))?;
    let checkpoint = read(&format!("generations/{generation}/checkpoint.json"))?;
    let turn = &checkpoint["turn"];
    if turn["type"] != "terminal"
        || turn["outcome"]["type"] != "completed"
        || manifest["session_id"] != id
    {
        return None;
    }
    let turn_id = turn["turn_id"].as_str()?;
    let entries = checkpoint["context"]["messages"].as_array()?;
    let mut all = Vec::new();
    if let Some(chunks) = manifest["checkpoint"]["chunks"].as_array() {
        for digest in chunks {
            let chunk = read(&format!("chunks/{}.json", digest.as_str()?))?;
            all.extend(chunk.as_array()?.iter().cloned());
        }
    }
    all.extend(entries.iter().cloned());
    let mut offered = false;
    let mut pending = BTreeSet::new();
    let mut finished = BTreeSet::new();
    let mut scripts = BTreeSet::new();
    for row in &all {
        // Timeout recovery is restricted to the initial, single prompt.
        if row["turn_id"] != turn_id {
            return None;
        }
        let msg = &row["message"];
        let content = msg["content"].as_array()?;
        match msg["role"].as_str()? {
            "user" if !offered => offered = true,
            "assistant" if offered => {
                for part in content.iter().filter(|part| part["type"] == "tool_call") {
                    let id = part["id"].as_str().filter(|id| token(id))?;
                    if part["name"] != "sakti_codemode"
                        || finished.contains(id)
                        || !pending.insert(id.to_owned())
                    {
                        return None;
                    }
                }
            }
            "tool" if offered => {
                let id = msg["tool_call_id"].as_str()?;
                if msg["name"] != "sakti_codemode"
                    || msg["outcome"] != "success"
                    || !pending.remove(id)
                    || !finished.insert(id.to_owned())
                {
                    return None;
                }
                let [body] = content.as_slice() else {
                    return None;
                };
                let receipt = serde_json::from_str::<evidence::Unique>(body["text"].as_str()?)
                    .ok()?
                    .0;
                let script = receipt["script_id"].as_str().filter(|id| valid_id(id))?;
                if receipt["status"] != "completed" || !scripts.insert(script.to_owned()) {
                    return None;
                }
            }
            _ => return None,
        }
    }
    (offered && pending.is_empty()).then_some(scripts)
}

pub(in super::super::super) struct Binding<'a> {
    run: &'a WorkerRun,
    store: &'a Path,
    guard: Guard,
}

impl<'a> Binding<'a> {
    pub(in super::super::super) fn prepare(
        command: &mut Command,
        root: &Path,
        cwd: &Path,
        grant: &'a toolkits::Grant,
    ) -> Result<Option<Self>, E> {
        let Some((run, store)) = grant.native_worker() else {
            return Ok(None);
        };
        if !matches_store(run, store) || cwd != store.join("cwd") {
            return Err(E::PolicyUnsupported);
        }
        let guard = plan::prepare_from(command, root, &root.join("vibe-home"))?
            .ok_or(E::PolicyUnsupported)?;
        // The first ACP session is an account probe when reopening. The
        // launcher hook must bind the fresh bridge to the real restored ID.
        let marker = match super::read_profile(&store.join(SNAPSHOT_FILE), SERIALIZED_LIMIT)? {
            Some(raw) => {
                serde_json::from_str::<Checkpoint>(&raw)
                    .map_err(|_| E::Protocol)?
                    .session_id
            }
            None => "new".to_owned(),
        };
        if marker != "new" && !valid_id(&marker) {
            return Err(E::PolicyUnsupported);
        }
        command.env("SAKTI_VIBE_CONTINUITY_SESSION", marker);
        Ok(Some(Self { run, store, guard }))
    }

    async fn account(&self, rpc: &mut Rpc, session: &str, domain: &Value) -> Result<String, E> {
        let identity = rpc
            .call("_identity/read", json!({"sessionId":session}))
            .await?;
        plan::identity(
            &identity,
            &json!(["sakti.vibe.worker.v1", domain, self.guard.profile_stamp]),
        )
    }

    pub(in super::super::super) async fn open(
        &self,
        grant: &toolkits::Grant,
        rpc: &mut Rpc,
        cwd: &Path,
        init: &Value,
        domain: &Value,
        bridge: &toolkits::mcp::Bridge,
    ) -> Result<(Value, String, String), E> {
        if init["agentCapabilities"]["loadSession"] != true {
            return Err(E::PolicyUnsupported);
        }
        let Response::Open { store, restore } = grant.worker_native_request(Request::Open).await?
        else {
            return Err(E::PolicyUnsupported);
        };
        if store != self.store {
            return Err(E::PolicyUnsupported);
        }
        let first = rpc
            .call("session/new", json!({"cwd":cwd,"mcpServers":[]}))
            .await?;
        let probe = first["sessionId"]
            .as_str()
            .filter(|id| valid_id(id))
            .ok_or(E::Protocol)?
            .to_owned();
        rpc.session_id = Some(probe.clone());
        let account = self.account(rpc, &probe, domain).await?;
        let Response::PrincipalAccepted = grant
            .worker_native_request(Request::Principal(
                Sha256::digest(account.as_bytes()).into(),
            ))
            .await?
        else {
            return Err(E::AuthRequired);
        };
        let Some(id) = restore else {
            return Ok((first, probe, account));
        };
        let saved = checkpoint(self.run, self.store, &id).ok_or(E::PolicyUnsupported)?;
        if account != saved.profile || bridge.ready() || probe == id {
            return Err(E::PolicyUnsupported);
        }
        rpc.call("session/close", json!({"sessionId":probe}))
            .await?;
        self.guard.restore(cwd, &saved)?;
        rpc.session_id = Some(id.clone());
        rpc.model = None;
        rpc.options = None;
        rpc.usage = None;
        let loaded = rpc
            .call(
                "session/load",
                json!({"sessionId":id,"cwd":cwd,"mcpServers":[]}),
            )
            .await?;
        if !bridge.ready()
            || loaded.get("sessionId").is_some_and(|actual| actual != &id)
            || self.account(rpc, &id, domain).await? != account
        {
            return Err(E::PolicyUnsupported);
        }
        Ok((loaded, id, account))
    }

    pub(in super::super::super) async fn message(
        &self,
        grant: &toolkits::Grant,
        session: &str,
        model: &str,
        thinking: &str,
        input: &Value,
    ) -> Result<Value, E> {
        let policy = evidence::codemode_policy(self.run, ADAPTER, OPTION, model, thinking)
            .ok_or(E::UnsupportedConfiguration)?;
        let response = grant
            .worker_native_request(Request::Ready {
                id: session.to_owned(),
                policy,
                bridge_context: None,
            })
            .await?;
        let initial = matches!(&response, Response::Prompt { .. })
            && checkpoint(self.run, self.store, session).is_none();
        let task = crate::worker_execution::native_resume::worker_message(
            self.run,
            input.get(2).ok_or(E::Protocol)?,
            response,
        )?;
        let mut blocks = Vec::new();
        if initial {
            blocks.push(input.get(0).ok_or(E::Protocol)?.clone());
        }
        blocks.push(json!({"type":"text","text":task}));
        Ok(Value::Array(blocks))
    }

    pub(in super::super::super) fn save(
        &self,
        cwd: &Path,
        session: &str,
        model: String,
        account: String,
    ) -> Result<(), E> {
        if !matches_store(self.run, self.store) {
            return Err(E::PolicyUnsupported);
        }
        let mut saved = self
            .guard
            .checkpoint(cwd, session, self.run.selection.clone(), account)?;
        saved.effective_model = Some(model);
        if !snapshot_configuration(&saved) {
            return Err(E::UnsupportedConfiguration);
        }
        let bytes = serde_json::to_vec(&saved).map_err(|_| E::Protocol)?;
        if bytes.len() as u64 > SERIALIZED_LIMIT {
            return Err(E::ReplyTooLarge);
        }
        disk::write(&self.store.join(SNAPSHOT_FILE), &bytes).map_err(|_| E::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn timeout_evidence_matches_complete_tool_pairs_in_the_single_native_turn() {
        let id = Uuid::new_v4().to_string();
        let script = Uuid::new_v4().to_string();
        let call = "provider-tool-id";
        let turn = "turn-1";
        let manifest = "generations/0000000000000001/manifest.json";
        let checkpoint = "generations/0000000000000001/checkpoint.json";
        let chunk = "chunks/context.json";
        let mut files = BTreeMap::from([
            (
                "CURRENT".to_owned(),
                json!({"generation":"0000000000000001"}).to_string(),
            ),
            (
                manifest.to_owned(),
                json!({"session_id":id,"checkpoint":{"chunks":["context"]}}).to_string(),
            ),
            (
                checkpoint.to_owned(),
                json!({"turn":{"type":"terminal","turn_id":turn,"outcome":{"type":"completed"}},
                "context":{"messages":[]}})
                .to_string(),
            ),
        ]);
        let entries = [
            json!({"turn_id":turn,"message":{"role":"user","content":[]}}),
            json!({"turn_id":turn,"message":{"role":"assistant","content":[{"type":"tool_call","id":call,"name":"sakti_codemode"}]}}),
            json!({"turn_id":turn,"message":{"role":"tool","name":"sakti_codemode","outcome":"success","tool_call_id":call,
                "content":[{"type":"text","text":json!({"script_id":script,"status":"completed"}).to_string()}]}}),
        ];
        files.insert(chunk.into(), json!(entries).to_string());
        assert_eq!(settled_results(&files, &id), Some(BTreeSet::from([script])));
        files.insert(chunk.into(), json!(entries[..2]).to_string());
        assert_eq!(settled_results(&files, &id), None);
        let mut other_turn = entries.clone();
        other_turn[2]["turn_id"] = json!("turn-2");
        files.insert(chunk.into(), json!(other_turn).to_string());
        assert_eq!(settled_results(&files, &id), None);
    }
}
