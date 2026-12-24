use super::{
    Harnesses,
    catalog::{Observation, probe_file},
    disk, launch, providers,
    registry::Record,
    session,
};
use sakti_protocol::{AgentAvailability, AgentDescriptor, AgentProbe, AgentProbeStatus as S};
use sakti_runtime_contract::RunErrorCode as E;
use std::path::Path;

impl Harnesses {
    // Bootstrap only the legacy default. Reads never spawn a process, install
    // an agent or promote an executable based merely on PATH availability.
    pub(crate) async fn preflight_default(&self) -> Result<(), String> {
        let rec = super::registry::get("mistral-vibe").ok_or("invalid_configuration")?;
        let dir = self.0.root.join("harnesses/mistral-vibe");
        if std::env::var_os("SAKTI_VIBE_ACP_BIN").is_some()
            || dir.join("active.json").is_file()
            || dir.join(&rec.version).join(".venv/bin/vibe-acp").is_file()
        {
            self.probe(rec).await?;
        }
        Ok(())
    }

    fn record(&self, r: &Record, path: &Path, descriptor: AgentDescriptor) -> Result<(), String> {
        let fingerprint = Observation::fingerprint(path).ok_or("store_unavailable")?;
        let p = self
            .0
            .root
            .join("harnesses")
            .join(r.key())
            .join(probe_file(r.key()));
        disk::json(
            &p,
            &Observation {
                executable: path.to_owned(),
                fingerprint,
                descriptor,
            },
        )
        .map_err(|_| "store_unavailable".into())
    }
    pub(super) async fn probe(&self, r: &'static Record) -> Result<AgentProbe, String> {
        let h = self.clone();
        let lease = h.lease().map_err(|_| "store_unavailable")?;
        // The HTTP observer may disappear; owning the child in a supervised job guarantees cleanup.
        tokio::spawn(async move {
            let _lease = lease;
            let cwd = h.workspace()?;
            let mut status = S::Unavailable;
            let mut negotiated = None;
            let mut restricted = None;
            let candidates = if r.key() == "codex" {
                providers::codex::candidates(&h.0.root, r)
            } else if r.key() == "pi" {
                providers::pi::rpc_program().into_iter().collect()
            } else {
                launch::candidates(&h.0.root, r)
            };
            if candidates.is_empty() {
                let p =
                    h.0.root
                        .join("harnesses")
                        .join(r.key())
                        .join(probe_file(r.key()));
                if p.exists() {
                    std::fs::remove_file(p).map_err(|_| "store_unavailable")?;
                }
            }
            for path in candidates.into_iter().take(5) {
                let result = if r.key() == "codex" {
                    providers::codex::exchange(
                        &h.0.root,
                        &cwd,
                        r,
                        &path,
                        None,
                        (h.0.stop.subscribe(), h.0.stop.subscribe()),
                        None,
                    )
                    .await
                } else if r.key() == "pi" {
                    providers::pi::session::exchange(
                        &h.0.root,
                        &cwd,
                        r,
                        &path,
                        None,
                        (h.0.stop.subscribe(), h.0.stop.subscribe()),
                        None,
                    )
                    .await
                } else {
                    session::exchange(
                        &h.0.root,
                        &cwd,
                        r,
                        &path,
                        None,
                        h.0.stop.subscribe(),
                        h.0.stop.subscribe(),
                    )
                    .await
                };
                match result {
                    Ok(mut v) => {
                        if r.key() == "pi" {
                            // Imported models are selectable candidates, not
                            // proof of authentication. Re-check against the
                            // exact guarded subprocess before session/prompt.
                            for model in super::pi_configured::inventory() {
                                if v.descriptor.models.len() >= 128 {
                                    break;
                                }
                                if !v
                                    .descriptor
                                    .models
                                    .iter()
                                    .any(|m| m.model_id == model.model_id)
                                {
                                    v.descriptor.models.push(model);
                                }
                            }
                        }
                        h.record(r, &path, v.descriptor.clone())?;
                        return Ok(AgentProbe {
                            agent_id: r.key().into(),
                            status: S::Ready,
                            protocol_version: (r.key() != "pi").then_some(1),
                            sign_in_hint: None,
                            catalog: Some(v.descriptor),
                        });
                    }
                    Err(f) => {
                        status = match f.code {
                            E::AuthRequired => S::AuthRequired,
                            E::PolicyUnsupported => S::PolicyUnsupported,
                            E::Unavailable | E::StartupBusy => S::Unavailable,
                            E::Cancelled => return Err("store_unavailable".into()),
                            _ => S::Incompatible,
                        };
                        negotiated = (r.key() != "pi"
                            && matches!(status, S::PolicyUnsupported | S::AuthRequired))
                        .then_some(1);
                        if matches!(status, S::PolicyUnsupported | S::AuthRequired) {
                            let d = AgentDescriptor {
                                agent_id: r.key().into(),
                                name: r.name.clone(),
                                availability: if status == S::PolicyUnsupported {
                                    AgentAvailability::Unsupported
                                } else {
                                    AgentAvailability::Unavailable
                                },
                                models: vec![],
                                options: vec![],
                            };
                            if status == S::AuthRequired {
                                h.record(r, &path, d)?;
                                restricted = None;
                                break;
                            }
                            restricted = Some((path.clone(), d));
                            continue;
                        }
                        let p =
                            h.0.root
                                .join("harnesses")
                                .join(r.key())
                                .join(probe_file(r.key()));
                        if p.exists() {
                            std::fs::remove_file(p).map_err(|_| "store_unavailable")?;
                        }
                    }
                }
            }
            if let Some((path, d)) = restricted {
                h.record(r, &path, d)?;
                status = S::PolicyUnsupported;
                negotiated = (r.key() != "pi").then_some(1);
            }
            Ok(AgentProbe {
                agent_id: r.key().into(),
                status,
                protocol_version: negotiated,
                sign_in_hint: (status == S::AuthRequired)
                    .then(|| providers::sign_in(r.key()).into()),
                catalog: None,
            })
        })
        .await
        .map_err(|_| "store_unavailable".to_string())?
    }
}
