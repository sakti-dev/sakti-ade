//! Antigravity has no native Full Access mode ID. Its pinned launch behavior
//! and the session-scoped Host ACL responder are a single, inseparable policy.
mod acp;

use crate::{
    harnesses::{
        Harnesses,
        worker_rpc::{self as rpc, Spec},
    },
    worker_execution::WorkerPort,
    worker_runtime_contract::{Enforcement, ProviderCapability},
};
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::json;
use std::fs;

const VERSION: &str = "1.5.29";
const OPTION: &str = "thought_level";

const SPEC: Spec = Spec {
    id: "antigravity",
    version: VERSION,
    option: OPTION,
    enforcement: Enforcement::NativeWithHostBridge,
    locate: |dir, entry, _| (entry == dir.join("antigravity")).then(|| entry.to_owned()),
    credential: "GEMINI_API_KEY",
    configure: |cmd, home, key| {
        cmd.args([
            "acp",
            "--process-per-session",
            "--dangerously-skip-permissions",
        ])
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
        let dir = home.join(".gemini/antigravity-cli");
        fs::create_dir_all(&dir).map_err(|_| E::Unavailable)?;
        let settings =
            json!({"agentMode":"","toolPermission":"request-review","modelProvider":"gemini"});
        cmd.env("GEMINI_API_KEY", key);
        fs::write(dir.join("settings.json"), settings.to_string()).map_err(|_| E::Unavailable)?;
        Ok(())
    },
    exchange: |wire, run, prompt| Box::pin(acp::turn(wire, run, prompt, None)),
};

pub(crate) fn capabilities(harnesses: &Harnesses) -> ProviderCapability {
    rpc::describe(harnesses, &SPEC)
}

pub(crate) fn managed(harnesses: Harnesses) -> WorkerPort {
    rpc::port(harnesses, &SPEC)
}
