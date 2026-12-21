//! Native continuation for explicitly opted-in Code Mode turns, not Worker recovery.
use super::super::super::{acp::Rpc, registry::Record, roles, toolkits};
use super::plan::{self, Guard};
use crate::plan::native::{
    InstructionDelivery as Delivery, NativePlan, TurnObservation, UsageSample,
};
use sakti_protocol::AgentSelection;
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;
use tokio::process::Command;
use uuid::Uuid;

pub(in super::super::super) struct Binding<'a> {
    guard: Guard,
    review_role: Option<&'static str>,
    selection: &'a AgentSelection,
    pub plan: &'a NativePlan,
    pub runtime: String,
    pub delivery: Delivery,
}

impl<'a> Binding<'a> {
    pub(in super::super::super) fn prepare(
        command: &mut Command,
        root: &Path,
        rec: &Record,
        executable: &Path,
        grant: &'a toolkits::Grant,
    ) -> Result<Option<Self>, E> {
        command.env_remove("SAKTI_VIBE_CONTINUITY_SESSION");
        let Some((selection, plan)) = grant.native_plan() else {
            return Ok(None);
        };
        let Some(delivery) = plan.delivery else {
            return Ok(None);
        };
        if grant.continuity_role().is_none()
            || plan.required_onboarding_identity.is_some()
            || plan.completed.get().is_some()
            || plan.observation.get().is_some()
            || selection.configuration.agent_id != rec.key()
            || !matches!(
                (plan.previous.is_some(), delivery),
                (false, Delivery::FallbackInitial)
                    | (true, Delivery::FallbackRefresh | Delivery::Retained)
            )
        {
            return Err(E::PolicyUnsupported);
        }
        let runtime = roles::runtime(rec, &[executable])?;
        if let Some(saved) = plan.previous.as_deref()
            && (saved.selection != *selection
                || saved.runtime.as_deref() != Some(runtime.as_str())
                || saved.vibe_session.is_none()
                || saved.effective_model.is_none()
                || !valid_id(&saved.session_id))
        {
            return Err(E::PolicyUnsupported);
        }
        let Some(guard) = plan::prepare_codemode(command, root)? else {
            return if plan.previous.is_none() {
                Ok(None)
            } else {
                Err(E::PolicyUnsupported)
            };
        };
        command.env(
            "SAKTI_VIBE_CONTINUITY_SESSION",
            plan.previous
                .as_deref()
                .map_or("new", |c| c.session_id.as_str()),
        );
        Ok(Some(Self {
            guard,
            review_role: grant.review_session(),
            selection,
            plan,
            runtime,
            delivery,
        }))
    }

    // Vibe's identity RPC requires a live session ID; authenticate on an empty
    // session before placing any saved transcript in the new private profile.
    pub(in super::super::super) async fn open(
        &self,
        rpc: &mut Rpc,
        cwd: &Path,
        init: &Value,
        domain: &Value,
        bridge: &toolkits::mcp::Bridge,
    ) -> Result<(Value, String, String), E> {
        if init["agentCapabilities"]["loadSession"] != true {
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
        let Some(saved) = self.plan.previous.as_deref() else {
            return Ok((first, probe, account));
        };
        if account != saved.profile {
            return Err(E::AuthRequired);
        }
        if bridge.ready() || probe == saved.session_id {
            return Err(E::PolicyUnsupported);
        }
        rpc.call("session/close", json!({"sessionId":probe}))
            .await?;
        self.guard.restore(cwd, saved)?;
        rpc.session_id = Some(saved.session_id.clone());
        rpc.model = None;
        rpc.options = None;
        rpc.usage = None;
        let loaded = rpc
            .call(
                "session/load",
                json!({
                    "sessionId": saved.session_id, "cwd": cwd, "mcpServers": []
                }),
            )
            .await?;
        if loaded
            .get("sessionId")
            .is_some_and(|v| v.as_str() != Some(saved.session_id.as_str()))
            || loaded
                .get("cwd")
                .is_some_and(|v| v.as_str() != cwd.to_str())
            || !bridge.ready()
        {
            return Err(E::PolicyUnsupported);
        }
        if self.account(rpc, &saved.session_id, domain).await? != account {
            return Err(E::AuthRequired);
        }
        Ok((loaded, saved.session_id.clone(), account))
    }

    pub(in super::super::super) async fn account(
        &self,
        rpc: &mut Rpc,
        id: &str,
        domain: &Value,
    ) -> Result<String, E> {
        let identity = rpc.call("_identity/read", json!({"sessionId":id})).await?;
        // Existing Wave 2 account domains must remain byte-for-byte unchanged.
        let domain = match self.review_role {
            Some(role) => json!([
                "sakti.vibe.review.v1",
                role,
                domain,
                self.guard.profile_stamp
            ]),
            None => json!(["sakti.vibe.codemode.v1", domain, self.guard.profile_stamp]),
        };
        plan::identity(&identity, &domain)
    }

    pub(in super::super::super) fn persist(
        &self,
        cwd: &Path,
        session: &str,
        model: &str,
        account: String,
        usage: Option<&Value>,
    ) -> Result<(), E> {
        let mut saved = self
            .guard
            .checkpoint(cwd, session, self.selection.clone(), account)?;
        if let Some(prior) = self.plan.previous.as_deref()
            && saved.vibe_session.as_ref().map(|s| &s.files)
                == prior.vibe_session.as_ref().map(|s| &s.files)
        {
            // A successful wire reply is not proof a stale pre-turn snapshot advanced.
            return Err(E::Protocol);
        }
        saved.runtime = Some(self.runtime.clone());
        saved.effective_model = Some(model.to_owned());
        // Vibe v3.2.1 acp/agent.py _send_usage_update: used is stats.context_tokens;
        // size is runtime.context_window. The prompt result counters are deltas, not occupancy.
        let usage = usage.and_then(|u| {
            let used = u["used_tokens"].as_u64()?;
            let limit = u["context_limit"].as_u64()?;
            (u["source"] == "acp" && limit > 0 && used <= limit).then(|| UsageSample {
                basis: format!(
                    "vibe.context_tokens.v1:{:x}",
                    Sha256::digest(
                        json!([self.runtime, session, model, limit])
                            .to_string()
                            .as_bytes()
                    )
                ),
                occupied_tokens: used,
            })
        });
        self.plan.completed.set(saved).map_err(|_| E::Protocol)?;
        self.plan
            .observation
            .set(TurnObservation {
                compaction_id: None,
                usage,
            })
            .map_err(|_| E::Protocol)
    }
}

fn valid_id(s: &str) -> bool {
    Uuid::parse_str(s).is_ok_and(|id| id.to_string() == s)
}

pub(in super::super::super) struct Rendered {
    pub blocks: Value,
    pub transition: &'static str,
}

pub(in super::super::super) fn render(
    input: &Value,
    delivery: Delivery,
    context: Option<&str>,
) -> Result<Rendered, E> {
    const HISTORY: &str = "Completed Host exchanges (JSON): ";
    const USER: &str = "Current user message (JSON string): ";
    let parts = input
        .as_array()
        .filter(|v| v.len() == 3 && v.iter().all(|p| p["type"] == "text"))
        .ok_or(E::Protocol)?;
    let standing = parts[0]["text"].as_str().ok_or(E::Protocol)?;
    let history = parts[1]["text"]
        .as_str()
        .and_then(|s| s.strip_prefix(HISTORY))
        .ok_or(E::Protocol)?;
    let exchanges: Vec<Value> = serde_json::from_str(history).map_err(|_| E::Protocol)?;
    let user: String = serde_json::from_str(
        parts[2]["text"]
            .as_str()
            .and_then(|s| s.strip_prefix(USER))
            .ok_or(E::Protocol)?,
    )
    .map_err(|_| E::Protocol)?;
    let initial = delivery == Delivery::FallbackInitial;
    let transition = if initial {
        if exchanges.is_empty() {
            "started"
        } else {
            "replacement"
        }
    } else {
        "continued"
    };
    let mut text = String::new();
    // A literal slash at the start is an ACP command, not an ordinary chat input.
    // Use a one-field envelope for it even on retained turns.
    if delivery == Delivery::Retained
        && context.is_none()
        && !user.trim_start().starts_with(['/', '<'])
        && !user.contains("<sakti_")
        && !user.contains("</sakti_")
        && !user.contains("<user_message")
        && !user.contains("</user_message>")
    {
        text = user;
    } else {
        match delivery {
            Delivery::Native => return Err(E::PolicyUnsupported),
            Delivery::FallbackInitial | Delivery::FallbackRefresh => {
                field(&mut text, "sakti_instructions", standing)?
            }
            Delivery::Retained => {}
        }
        if initial && !exchanges.is_empty() {
            field(&mut text, "sakti_completed_history", history)?;
        }
        if let Some(context) = context {
            field(&mut text, "sakti_turn_context", context)?;
        }
        field(&mut text, "user_message", &user)?;
    }
    Ok(Rendered {
        blocks: json!([{"type":"text","text":text}]),
        transition,
    })
}

/// Strict Worker Ready uses a task body, not the role session renderer. Keep
/// the same escaped context grammar for its changed facts.
pub(in super::super::super) fn worker_context(value: &str) -> Result<String, E> {
    let mut block = String::new();
    field(&mut block, "sakti_turn_context", value)?;
    Ok(block)
}

fn field(out: &mut String, tag: &str, value: &str) -> Result<(), E> {
    out.push('<');
    out.push_str(tag);
    out.push('>');
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\r' => out.push_str("&#13;"),
            // Reject characters that cannot be represented in XML 1.0, never alter them.
            ch if (ch < ' ' && ch != '\n' && ch != '\t')
                || matches!(ch, '\u{fffe}' | '\u{ffff}') =>
            {
                return Err(E::UnsupportedConfiguration);
            }
            _ => out.push(ch),
        }
        if out.len() > 256 * 1024 {
            return Err(E::ReplyTooLarge);
        }
    }
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
    if out.len() > 256 * 1024 {
        return Err(E::ReplyTooLarge);
    }
    Ok(())
}
